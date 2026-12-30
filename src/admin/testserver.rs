// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console's requests against the local test server (docs/testing.md): each change goes through the same question and worker
//! function as in the app. Server-wide changes are made one test at a time and put back. "Revoke everyone" is left out: it would sign the
//! other tests out.
mod console;
mod pages;

use super::accounts::{self, Bot};
use super::actions::{self, Act, Secret, Want};
use super::config::{self, Change, Loaded, PAGES};
use super::env_actions::{self, Action};
use super::hooks::{self, Detail as Hook, Kind};
use super::list::Item;
use super::schemes::{self, system_scheme};
use super::schemes_edit::{self as edit, Changes, ModChanges};
use super::schemes_team::Write as SchemeWrite;
use super::spaces::{self, Act as SpaceAct, Fresh, Member};
use super::users::{self, Team};
use super::{Space, channel_target, channels, crud, oauth_apps, plugins, team_target, teams};
use crate::api::Client;
use crate::security::{self, Act as MyAct, Done, Reply};
use crate::testhttp;
use crate::testserver::{MAIL_HOST, Server, Undo, alone, global, mail, mailbox, my, now_ms, outsider, patch, person, refused, room, token_in, unique};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

// ---- users and bots

pub(crate) fn new_user(admin: &Client, name: &str, password: &str) -> String {
    let w = accounts::Write::CreateUser { email: format!("{name}@example.com"), username: name.into(), first: "In".into(), last: "Test".into(), password: Secret(password.into()) };
    assert!(matches!(accounts::fetch(admin, accounts::Req::Write(Box::new(w))), Ok(accounts::Ans::Wrote { .. })), "the user was not created");
    admin.search_users(name).unwrap().into_iter().find(|u| u.username == name).expect("the new user").id
}

/// Deactivates a user or a bot (the server has no lasting delete for them by default).
pub(crate) fn off(admin: &Client, id: &str) -> Result<(), String> {
    admin.raw("DELETE", &format!("/users/{id}"), None).map(drop).map_err(|e| e.to_string())
}

pub(crate) fn password() -> String {
    format!("Aa1!{}", unique())
}

/// One confirmed change to a user as they are now, and the user read again.
fn change(admin: &Client, id: &str, act: Act) -> (Result<String, String>, users::Detail) {
    let want = Want { me: admin.me().unwrap().id, team_roles: true, all_teams: true, sessions: true };
    let (_, mut w) = actions::ask("", &users::read(admin, id, &want).unwrap(), act);
    w.want = want;
    let (r, d) = actions::write(admin, w);
    (r, *d.expect("the user read again"))
}

pub(crate) fn revoke_sessions(admin: &Client, id: &str) {
    change(admin, id, Act::RevokeSessions).0.unwrap();
}

#[test]
#[ignore = "needs the local test server"]
fn users_teams_and_sessions() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global(); // another test asks for verified email addresses
    let (name, first, second) = (unique(), password(), password());
    let id = new_user(&admin, &name, &first);
    let _undo = Undo("a test user's deactivation", || off(&admin, &id));
    let login = |password: &str| Client::login(&s.url, &name, password, "");
    let ok = |act| {
        let (r, d) = change(&admin, &id, act);
        r.unwrap();
        d
    };

    let seed = admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team");
    let team = || Team { id: seed.id.clone(), name: "Test".into(), admin: None };
    let d = ok(Act::AddTeam(team()));
    let teams = d.teams.unwrap();
    assert_eq!((teams.len(), teams[0].admin), (1, Some(false)));
    // the server keeps these from an administrator, so the page does not show them (bead mtl-cl0d)
    let v = admin.get_value(&format!("/users/{id}")).unwrap();
    assert!(v["email_verified"].is_null() && v["last_password_update"].is_null());
    assert!(d.all_teams.iter().any(|t| t.0 == seed.id));
    assert_eq!(ok(Act::TeamAdmin(team(), true)).teams.unwrap()[0].admin, Some(true));
    assert_eq!(ok(Act::TeamAdmin(team(), false)).teams.unwrap()[0].admin, Some(false));
    assert!(ok(Act::LeaveTeam(team())).teams.unwrap().is_empty());

    let one = login(&first).unwrap();
    // people do see their own; `false` is left out
    let verified = || one.get_value("/users/me").unwrap()["email_verified"] == true;
    assert!(verified(), "the new account's email is not verified");
    ok(Act::Patch(vec![("email", format!("{name}@example.org"))]));
    assert!(!verified());
    ok(Act::VerifyEmail);
    assert!(verified());
    let d = ok(Act::Patch(vec![("nickname", "Nick".into()), ("position", "Tester".into())]));
    assert_eq!((d.nickname.as_str(), d.position.as_str()), ("Nick", "Tester"));
    let sessions = d.sessions.unwrap();
    assert_eq!(sessions.len(), 1);
    assert!(ok(Act::RevokeSession(sessions[0].id.clone(), String::new())).sessions.unwrap().is_empty());
    assert!(refused(one.me(), "401"), "a revoked session still works");
    let (two, three) = (login(&first).unwrap(), login(&first).unwrap());
    ok(Act::RevokeSessions);
    assert!(refused(two.me(), "401") && refused(three.me(), "401"), "a revoked session still works");

    ok(Act::SetPassword(Secret(second.clone())));
    assert!(refused(login(&first), "401") && login(&second).is_ok(), "the password was not changed");
    assert_eq!(ok(Act::SetRole("system_admin")).row.role, "System admin");
    // several at once (the custom group manager is the only other one this server gives without a licence), and one of them taken away
    let held = |d: users::Detail| d.roles.into_iter().filter(|r| r != "system_user").collect::<Vec<_>>();
    assert_eq!(held(ok(Act::SetRole("system_custom_group_admin"))), ["system_admin", "system_custom_group_admin"]);
    assert_eq!(held(ok(Act::TakeRole("system_admin"))), ["system_custom_group_admin"]);
    // the System Roles page finds them there (few hold it, so the first page has them all)
    let Ok(users::Ans::Holders { rows, facts: Some(_), .. }) = users::fetch(&admin, users::Req::Holders(users::Query { role: "system_custom_group_admin", ..Default::default() })) else { panic!("no list") };
    assert!(rows.iter().any(|r| r.id == id));
    assert_eq!(ok(Act::SetRole("")).row.role, "Member");
    // the other administrator roles need a licence that this server does not have
    for r in ["system_manager", "system_user_manager", "system_read_only_admin", "system_shared_channel_manager"] {
        assert!(change(&admin, &id, Act::SetRole(r)).0.unwrap_err().contains("not supported by current license"), "{r}");
    }
    assert!(ok(Act::SetActive(false)).row.off);
    assert!(refused(login(&second), "401"), "a deactivated user signed in");
    assert!(!ok(Act::SetActive(true)).row.off);
    assert!(login(&second).is_ok());
    ok(Act::SetActive(false));

    // refused before anything is sent: an old copy, and my own account
    let stale = users::read(&admin, &id, &Want::default()).unwrap();
    ok(Act::SetActive(true));
    assert!(refused(actions::write(&admin, actions::ask("", &stale, Act::SetActive(false)).1).0, "changed on the server after"));
    assert!(refused(change(&admin, &admin.me().unwrap().id, Act::SetActive(false)).0, "your own account"));
    assert!(!ok(Act::RevokeSessions).row.off);
}

fn bot(c: &Client, w: accounts::Write) -> Result<(Option<Box<Bot>>, Option<Secret>), String> {
    match accounts::fetch(c, accounts::Req::Write(Box::new(w)))? {
        accounts::Ans::Wrote { bot, token, .. } => Ok((bot, token)),
        accounts::Ans::Unsure(e) => Err(format!("unsure: {e}")),
        _ => unreachable!(),
    }
}

#[test]
#[ignore = "needs the local test server"]
fn bots_and_their_tokens() {
    use accounts::Write::{CreateBot, NewToken, PatchBot, SetBot};
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.EnableBotAccountCreation", "true");
    let name = unique();
    let made = bot(&admin, CreateBot(vec![("username", name.clone()), ("display_name", "Robot".into())])).unwrap().0.unwrap();
    assert_eq!((made.username.as_str(), made.name.as_str(), made.off), (name.as_str(), "Robot", false));
    let id = || made.id.clone();
    let _undo = Undo("a test bot's deactivation", || off(&admin, &made.id));
    let patched = bot(&admin, PatchBot { id: id(), stamp: made.stamp, values: vec![("description", "Beeps".into())] }).unwrap().0.unwrap();
    assert_eq!((patched.description.as_str(), patched.name.as_str()), ("Beeps", "Robot"));
    assert!(refused(bot(&admin, SetBot { id: id(), stamp: made.stamp, on: false }), "changed on the server after"), "an old copy was accepted");

    let token = bot(&admin, NewToken { id: id(), description: "test".into() }).unwrap().1.expect("token");
    let robot = Client::from_token(&s.url, &token.0).unwrap();
    assert_eq!(robot.me().unwrap().username, name);
    let off = bot(&admin, SetBot { id: id(), stamp: patched.stamp, on: false }).unwrap().0.unwrap();
    assert!(off.off && refused(robot.me(), "401"), "a disabled bot's token still works");
    let listed = (0..100).find_map(|page| match accounts::fetch(&admin, accounts::Req::List(accounts::Query { page, ..Default::default() })) {
        Ok(accounts::Ans::List { rows, more }) => rows.into_iter().find(|b| b.id == made.id).map(Some).or((!more).then_some(None)),
        _ => panic!("no list of bots"),
    });
    assert!(listed.flatten().is_some_and(|b| b.off), "the disabled bot is not listed");
    let on = bot(&admin, SetBot { id: id(), stamp: off.stamp, on: true }).unwrap().0.unwrap();
    assert!(!on.off && robot.me().is_ok(), "the token does not work after enabling the bot again");
}

#[test]
#[ignore = "needs the local test server"]
fn a_bots_tokens_and_owner() {
    use accounts::TokenAct::{Disable, Enable, Revoke};
    use accounts::Write::{Assign, CreateBot, NewToken, SetToken};
    let s = Server::get();
    let (admin, me) = (s.login("admin"), person(&s));
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.EnableBotAccountCreation", "true");
    let made = bot(&admin, CreateBot(vec![("username", unique())])).unwrap().0.unwrap();
    let id = || made.id.clone();
    let _undo = Undo("a test bot's deactivation", || off(&admin, &made.id));
    let robot = |what: &str| Client::from_token(&s.url, &bot(&admin, NewToken { id: id(), description: what.into() }).unwrap().1.expect("token").0).unwrap();
    let (one, two) = (robot("one"), robot("two"));
    let open = || match accounts::fetch(&admin, accounts::Req::Detail(id())) {
        Ok(accounts::Ans::Detail(b)) => b,
        _ => panic!("the bot could not be opened"),
    };
    let shown = open();
    let tokens = shown.tokens.unwrap();
    assert!(tokens.len() == 2 && tokens.iter().all(|t| t.on && t.expires == 0));
    let first = || tokens.iter().find(|t| t.description == "one").unwrap().clone();
    let does = |token, act| bot(&admin, SetToken { id: id(), token, act }).map(|r| r.0.unwrap().tokens.unwrap());

    let now = does(first(), Disable).unwrap();
    let paused = now.iter().find(|t| t.description == "one").unwrap().clone();
    assert!(!paused.on && refused(one.me(), "401") && two.me().is_ok(), "only the one token stops");
    assert!(refused(does(first(), Disable), "changed or is gone"), "an old copy was accepted");
    assert!(does(paused, Enable).unwrap().iter().all(|t| t.on) && one.me().is_ok());
    let left = does(first(), Revoke).unwrap();
    assert!(left.len() == 1 && left[0].description == "two" && refused(one.me(), "401") && two.me().is_ok());
    assert!(refused(does(first(), Enable), "changed or is gone"), "a revoked token came back");

    // the owner: a person, by name; not a bot, and not over a change made since
    assert_eq!(shown.owner, format!("@{}", admin.me().unwrap().username));
    let give = |to: &str, stamp| bot(&admin, Assign { id: id(), stamp, to: to.into() }).map(|r| r.0.unwrap().owner);
    assert!(refused(give(&made.username, open().stamp), "a bot cannot own a bot"));
    assert!(refused(give(&me.name, open().stamp - 1), "changed on the server after"));
    assert_eq!(give(&format!("@{}", me.name), open().stamp).unwrap(), format!("@{}", me.name));
    assert!(open().owner == format!("@{}", me.name) && two.me().is_ok());
}

// ---- teams and channels

fn on_team(c: &Client, id: &str, act: SpaceAct) -> (Result<String, String>, teams::Detail) {
    let Ok(teams::Ans::Detail(d)) = teams::fetch(c, teams::Req::Detail(id.into())) else { panic!("no team") };
    match spaces::write(c, spaces::ask("", &team_target(&d), act).1) {
        (r, Some(Fresh::Team(d))) => (r, *d),
        _ => panic!("the team was not read again"),
    }
}

fn channel_row(c: &Client, id: &str) -> channels::Row {
    channels::row(&c.get_value(&format!("/channels/{id}")).unwrap()).unwrap()
}

fn on_channel(c: &Client, id: &str, act: SpaceAct) -> (Result<String, String>, channels::Row, i64) {
    match spaces::write(c, spaces::ask("", &channel_target(&channel_row(c, id)), act).1) {
        (r, Some(Fresh::Channel(row, n))) => (r, *row, n.unwrap()),
        _ => panic!("the channel was not read again"),
    }
}

fn members(c: &Client, space: Space, id: &str) -> Result<Vec<Member>, String> {
    spaces::fetch(c, spaces::Req { space, id: id.into(), page: 0, term: String::new() }).map(|a| a.rows)
}

#[test]
#[ignore = "needs the local test server"]
fn team_actions() {
    let s = Server::get();
    let (admin, bob) = (s.login("admin"), s.login("bob"));
    let name = unique();
    let req = crate::teamdlg::TeamReq::Create(json!({"name": name, "display_name": "Integration team", "type": "O"}));
    let id = crate::teamdlg::run(&admin, "", &req).unwrap()["id"].as_str().unwrap().to_string();
    let ok = |act| {
        let (r, d) = on_team(&admin, &id, act);
        r.unwrap();
        d
    };
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{id}"), None).map(drop).map_err(|e| e.to_string()));
    let open = |d: &teams::Detail| (d.row.access, d.joinable);
    assert_eq!(open(&ok(SpaceAct::Privacy(true))), ("Open", Some(true)));
    assert_eq!(open(&ok(SpaceAct::Privacy(false))), ("Invite only", Some(false)));
    assert_eq!(ok(SpaceAct::Domains("example.com".into())).domains, "example.com");
    assert_eq!(ok(SpaceAct::Domains(String::new())).domains, "");

    ok(SpaceAct::Add("bob".into()));
    let who = || members(&admin, Space::Team, &id).unwrap().into_iter().find(|m| m.username == "bob");
    assert!(!who().unwrap().admin && bob.teams().unwrap().iter().any(|t| t.id == id));
    ok(SpaceAct::Role(who().unwrap(), true));
    assert!(who().unwrap().admin);
    let find = |term: &str| spaces::fetch(&admin, spaces::Req { space: Space::Team, id: id.clone(), page: 0, term: term.into() }).unwrap().rows;
    assert!(find("bo").iter().any(|m| m.username == "bob" && m.admin) && find("alice").is_empty(), "the search is for members only");
    ok(SpaceAct::Role(who().unwrap(), false));
    ok(SpaceAct::Remove(who().unwrap()));
    assert!(who().is_none() && !bob.teams().unwrap().iter().any(|t| t.id == id));
    assert!(on_team(&admin, &id, SpaceAct::Add(unique())).0.unwrap_err().contains("There is no user"));

    assert!(ok(SpaceAct::Archive).row.archived);
    let Ok(teams::Ans::List { rows, .. }) = teams::fetch(&admin, teams::Req::List(teams::Query { term: name.clone(), page: 0 })) else { panic!("no list of teams") };
    assert!(rows.iter().any(|r| r.id == id && r.archived));
    assert!(!ok(SpaceAct::Restore).row.archived);
}

#[test]
#[ignore = "needs the local test server"]
fn channel_actions() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let (id, name) = (channel.id.clone(), channel.name.clone());
    let ok = |act| {
        let (r, row, n) = on_channel(&admin, &id, act);
        r.unwrap();
        (row, n)
    };
    let shown = channel_row(&admin, &id);
    assert_eq!(ok(SpaceAct::Privacy(false)).0.kind, "Private");
    assert!(refused(spaces::write(&admin, spaces::ask("", &channel_target(&shown), SpaceAct::Archive).1).0, "changed on the server after"), "an old copy was accepted");
    // the administrator is not in this private channel: everything below works from outside
    let who = |name: &str| members(&admin, Space::Channel, &id).unwrap().into_iter().find(|m| m.username == name);
    assert!(who("alice").unwrap().admin && who("admin").is_none());
    let bobs = who("bob").unwrap();
    ok(SpaceAct::Role(bobs, true));
    assert!(who("bob").unwrap().admin);
    ok(SpaceAct::Role(who("bob").unwrap(), false));
    assert_eq!(ok(SpaceAct::Remove(who("bob").unwrap())).1, 1);
    assert!(refused(bob.channel(&id), "403") && refused(members(&bob, Space::Channel, &id), "do not have permission"), "someone outside can read a private channel");
    assert_eq!(ok(SpaceAct::Add("bob".into())).1, 2);
    assert!(bob.channel(&id).is_ok());

    let find = |archived| match channels::fetch(&admin, channels::Req::List(channels::Query { term: name.clone(), archived, ..Default::default() })) {
        Ok(channels::Ans::List { rows, .. }) => rows.iter().any(|r| r.id == id),
        _ => panic!("no list of channels"),
    };
    assert!(ok(SpaceAct::Archive).0.archived_at > 0);
    assert!(find(channels::Archived::Only) && !find(channels::Archived::Active));
    assert_eq!(ok(SpaceAct::Restore).0.archived_at, 0);
    assert!(find(channels::Archived::Active) && !find(channels::Archived::Only));
    assert_eq!(ok(SpaceAct::Privacy(true)).0.kind, "Public");
}

// ---- settings

fn load(admin: &Client) -> Result<Loaded, String> {
    match config::fetch(admin, config::Req::Load)? {
        config::Ans::Loaded(l) => Ok(*l),
        _ => unreachable!(),
    }
}

/// What typing `text` into the box of `path` would change, as the settings page works it out.
fn typed(now: &Loaded, path: &str, text: &str) -> Vec<Change> {
    let (fields, field) = PAGES.iter().find_map(|p| Some((p.1, p.1.iter().find(|f| f.path == path)?))).expect("a setting on a page");
    config::changes(now, fields, &HashMap::from([(field.path, Secret(text.into()))])).unwrap()
}

fn save(admin: &Client, path: &str, text: &str) -> Result<(), String> {
    let changes = typed(&load(admin)?, path, text);
    if changes.is_empty() {
        return Ok(());
    }
    match config::fetch(admin, config::Req::Save(changes))? {
        config::Ans::Saved(Some(_), ignored) if ignored.is_empty() => Ok(()),
        _ => Err("not applied".into()),
    }
}

/// Changes one setting; the old value comes back when the result is dropped. Hold `global()`.
pub(crate) fn set<'a>(admin: &'a Client, path: &'static str, text: &str) -> Undo<impl FnMut() -> Result<(), String> + 'a> {
    let was = PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).and_then(|f| load(admin).unwrap().text(f)).expect("the setting's value");
    // before the change: one that was made although its answer was lost is put back too
    let undo = Undo(path, move || save(admin, path, &was));
    save(admin, path, text).unwrap();
    undo
}

#[test]
#[ignore = "needs the local test server"]
fn saving_a_setting_changes_only_that_one() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let raw = || admin.get_value("/config").unwrap();
    let mut before = raw();
    {
        let _undo = set(&admin, "TeamSettings.CustomDescriptionText", "changed by a test");
        let mut now = raw();
        assert_eq!(now["TeamSettings"]["CustomDescriptionText"].take(), "changed by a test");
        let mut same = before.clone();
        same["TeamSettings"]["CustomDescriptionText"].take();
        assert!(now == same, "another setting changed too");
        // typed from an old copy
        let old = Loaded::new(before.clone(), Value::Null);
        assert!(refused(config::fetch(&admin, config::Req::Save(typed(&old, "TeamSettings.CustomDescriptionText", "from an old copy"))), "changed on the server after"));
    }
    assert!(raw() == before.take(), "the setting was not put back");

    // tools/testserver/compose.yaml sets the site URL by an environment variable
    let now = load(&admin).unwrap();
    assert!(now.locked("ServiceSettings.SiteURL") && !now.locked("TeamSettings.SiteName"));
    assert!(typed(&now, "ServiceSettings.SiteURL", "http://elsewhere.example.com").is_empty());
}

#[test]
#[ignore = "needs the local test server"]
fn environment_actions() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let _one = global();
    let run = |action, changes| {
        let (_, req) = env_actions::ask("", action, &load(&admin)?, changes)?;
        config::fetch(&admin, req)
    };
    let ran = |action| match run(action, vec![]).unwrap() {
        config::Ans::Ran(a, now) => assert_eq!((a, now.is_some()), (action, action.changes_config())),
        _ => unreachable!(),
    };
    ran(Action::PurgeCaches);
    ran(Action::ReloadConfig);
    ran(Action::InvalidateInvites);
    assert_eq!(alice.me().unwrap().username, "alice", "purging or reloading ended a session");

    let _undo = set(&admin, "FileSettings.EnablePublicLink", "true");
    let (_, channel) = room(&alice, &bob);
    let file = alice.upload(&channel.id, "public.txt", &b"for all"[..], 7).unwrap();
    alice.send(&channel.id, "", "a file", std::slice::from_ref(&file), &Default::default(), "").unwrap();
    let old = alice.public_link(&file).unwrap();
    // someone without an account: the app has no call for that
    let visit = |link: &str| outsider(link, None);
    assert_eq!(visit(&old), 200);
    ran(Action::NewSalt);
    let new = alice.public_link(&file).unwrap();
    assert_eq!((visit(&old), visit(&new)), (400, 200));

    // the site URL is how this computer reaches the container; inside it the server listens on another port
    assert!(run(Action::TestSiteUrl, vec![]).is_err_and(|e| e.contains("not a valid live URL")));
    let field = PAGES.iter().flat_map(|p| p.1).find(|f| f.path == "ServiceSettings.SiteURL").unwrap();
    let inside = Change { field, was: String::new(), to: Secret("http://127.0.0.1:8065".into()) };
    assert!(run(Action::TestSiteUrl, vec![inside]).is_ok());
}

// ---- permissions

/// The permissions of each role the system scheme shows, by role name.
fn roles(c: &Client) -> HashMap<String, HashSet<String>> {
    let names: Vec<String> = system_scheme().roles.into_iter().flatten().filter(|n| !n.is_empty()).collect();
    let v = c.post_value("/roles/names", json!(names)).unwrap();
    let perms = |r: &Value| r["permissions"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect();
    v.as_array().unwrap().iter().map(|r| (r["name"].as_str().unwrap().to_string(), perms(r))).collect()
}

#[test]
#[ignore = "needs the local test server"]
fn permission_editor_round_trip() {
    let s = Server::get();
    let admin = s.login("admin");
    alone(); // the members' role is everyone's
    let scheme = system_scheme();
    let shown = || match schemes::fetch(&admin, schemes::Req::Roles(Box::new(system_scheme())))? {
        schemes::Ans::Roles(_, _, roles) => Ok::<_, String>(roles),
        _ => unreachable!(),
    };
    // one that no other test uses
    const PERM: &str = "create_custom_group";
    let save = |on: bool| schemes::fetch(&admin, schemes::Req::SaveRoles(edit::plan(&scheme, &shown()?, &Changes::from([((1, PERM), on)])))).map(drop);
    let before = roles(&admin);
    let had = before["system_user"].contains(PERM);
    let stale = edit::plan(&scheme, &shown().unwrap(), &Changes::from([((1, PERM), !had)]));
    {
        let _undo = Undo("the members' role", || save(had));
        save(!had).unwrap();
        let mut want = before.clone();
        let user = want.get_mut("system_user").unwrap();
        if had { user.remove(PERM) } else { user.insert(PERM.into()) };
        assert!(roles(&admin) == want, "something else changed too");
        assert!(refused(schemes::fetch(&admin, schemes::Req::SaveRoles(stale)), "changed on the server after"), "an old copy was accepted");
    }
    assert!(roles(&admin) == before, "the role was not put back");
}

#[test]
#[ignore = "needs the local test server"]
fn channel_moderation_round_trip() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let shown = || match schemes::fetch(&admin, schemes::Req::Moderations(channel.id.clone())).unwrap() {
        schemes::Ans::Moderations(m) => m,
        _ => unreachable!(),
    };
    let set = |on: bool| {
        let now = shown();
        let patch = edit::moderation_patch(&now, &ModChanges::from([(("create_post".to_string(), false), on)]));
        assert_eq!(patch, json!([{"name": "create_post", "roles": {"members": on}}]));
        schemes::fetch(&admin, schemes::Req::SaveModerations(channel.id.clone(), now, patch)).map(drop).unwrap();
    };
    let may_post = || bob.send(&channel.id, "", "may I?", &[], &Default::default(), "");
    let before = shown();
    set(false);
    assert!(refused(may_post(), "403"), "a member may still post");
    set(true);
    assert!(may_post().is_ok() && shown() == before);
}

// ---- webhooks and slash commands

fn write_hook(c: &Client, w: hooks::Write) -> Result<Option<Box<Hook>>, String> {
    match hooks::fetch(c, hooks::Req::Write(Box::new(w)))? {
        hooks::Ans::Wrote { detail, .. } => Ok(detail),
        hooks::Ans::Unsure(e) => Err(format!("unsure: {e}")),
        _ => unreachable!(),
    }
}

fn listed(c: &Client, kind: Kind, team: &str, id: &str) -> bool {
    match hooks::fetch(c, hooks::Req::List(hooks::Query { kind, team: team.into(), ..Default::default() })) {
        Ok(hooks::Ans::List { rows, .. }) => rows.iter().any(|r| r.id == id),
        _ => panic!("no list"),
    }
}

fn delete_hook(c: &Client, d: &Hook) {
    write_hook(c, hooks::Write::Delete { kind: d.kind, id: d.row.id.clone(), stamp: d.stamp }).unwrap();
}

#[test]
#[ignore = "needs the local test server"]
fn webhooks() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);
    let create = |kind, values| write_hook(&admin, hooks::Write::Create { kind, team: team.clone(), values }).unwrap().expect("the new webhook");
    let title = |d: &Hook, t: &str| write_hook(&admin, hooks::Write::Update { kind: d.kind, id: d.row.id.clone(), stamp: d.stamp, values: vec![("display_name", t.into())] });

    let made = create(Kind::Incoming, vec![("display_name", "Builds".into()), ("channel", channel.name.clone())]);
    assert!(listed(&admin, Kind::Incoming, &team, &made.row.id));
    let renamed = title(&made, "Nightly builds").unwrap().unwrap();
    assert_eq!((renamed.row.name.as_str(), &renamed.values[2]), ("Nightly builds", &channel.name));
    assert!(refused(title(&made, "from an old copy"), "changed on the server after"));
    // what the other program does with the address the app shows
    let call = |text: &str| outsider(&renamed.secret(&s.url), Some(json!({"text": text})));
    assert!(call("the build is green") == 200 && bob.posts(&channel.id).unwrap().iter().any(|p| p.message == "the build is green"));
    delete_hook(&admin, &renamed);
    assert_eq!(call("too late"), 400);
    assert!(!listed(&admin, Kind::Incoming, &team, &made.row.id));

    // nothing in the channel starts with the trigger word, so the address is never called
    let made = create(Kind::Outgoing, vec![("display_name", "Deploys".into()), ("channel", channel.name.clone()), ("trigger_words", unique()), ("callback_urls", "http://127.0.0.1:9/hook".into())]);
    let token = made.secret("");
    let renamed = title(&made, "Releases").unwrap().unwrap();
    assert!(!token.is_empty() && renamed.secret("") == token, "saving lost the token");
    let fresh = write_hook(&admin, hooks::Write::Regenerate { kind: Kind::Outgoing, id: renamed.row.id.clone(), stamp: renamed.stamp }).unwrap().unwrap();
    assert!(!fresh.secret("").is_empty() && fresh.secret("") != token);
    delete_hook(&admin, &fresh);
    assert!(!listed(&admin, Kind::Outgoing, &team, &fresh.row.id));
}

#[test]
#[ignore = "needs the local test server"]
fn slash_command() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let _one = global();
    let (team, channel) = room(&alice, &bob);
    // the command calls the server's own robots.txt, a small plain text, from inside the container
    let word = unique();
    let values = vec![("trigger", word.clone()), ("url", "http://127.0.0.1:8065/robots.txt".into()), ("method", "G".into()), ("auto_complete", "true".into())];
    let made = write_hook(&admin, hooks::Write::Create { kind: Kind::Command, team: team.clone(), values }).unwrap().expect("the new command");
    assert!(listed(&admin, Kind::Command, &team, &made.row.id));
    assert!(bob.commands(&team).unwrap().to_string().contains(&word));
    let run = || bob.execute_command(&team, &channel.id, "", &format!("/{word} now")).map_err(|e| e.to_string());
    {
        let _undo = set(&admin, "ServiceSettings.AllowedUntrustedInternalConnections", "127.0.0.1");
        assert!(run().unwrap()["text"].as_str().is_some_and(|t| t.starts_with("User-agent")), "the command's answer did not come back");
    }
    let token = made.secret("");
    let edit = |c: &Client| write_hook(c, hooks::Write::Update { kind: Kind::Command, id: made.row.id.clone(), stamp: made.stamp, values: vec![("display_name", "Robots".into())] });
    assert!(refused(edit(&bob), "404"), "a member changed someone's command");
    let edited = edit(&admin).unwrap().unwrap();
    assert!(edited.values.iter().any(|v| v == "Robots") && edited.secret("") == token, "saving lost the token");
    assert!(refused(edit(&admin), "changed on the server after"));
    let fresh = write_hook(&admin, hooks::Write::Regenerate { kind: Kind::Command, id: made.row.id.clone(), stamp: edited.stamp }).unwrap().unwrap();
    assert!(!token.is_empty() && fresh.secret("") != token);
    delete_hook(&admin, &fresh);
    assert!(run().unwrap_err().starts_with("404"), "a deleted command still runs");
}

/// The other program is the test: what it gets from an outgoing webhook and a command, with the token the page shows.
#[test]
#[ignore = "needs the local test server"]
fn the_other_program_gets_the_token_the_page_shows() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.AllowedUntrustedInternalConnections", MAIL_HOST);
    let (team, channel) = room(&alice, &bob);
    let (tx, calls) = std::sync::mpsc::channel();
    let here = testhttp::serve(usize::MAX, move |r| {
        let json = serde_json::from_slice::<Value>(&r.body);
        let form = url::form_urlencoded::parse(&r.body).map(|(k, v)| (k.into_owned(), Value::from(v))).collect::<serde_json::Map<_, _>>();
        let _ = tx.send((json.is_ok(), json.unwrap_or(form.into())));
        testhttp::answer(200, r#"{"text": "on its way", "response_type": "in_channel"}"#)
    });
    let url = format!("http://{MAIL_HOST}:{}/hook", here.rsplit(':').next().unwrap());
    let call = || calls.recv_timeout(std::time::Duration::from_secs(30)).expect("the server called nobody");
    let write = |c: &Client, w| write_hook(c, w);
    let regenerate = |d: &Hook| write(&admin, hooks::Write::Regenerate { kind: d.kind, id: d.row.id.clone(), stamp: d.stamp }).unwrap().unwrap();
    let refused_to_bob = |d: &Hook| {
        let (kind, id, stamp) = (d.kind, d.row.id.clone(), d.stamp);
        let list = hooks::fetch(&bob, hooks::Req::List(hooks::Query { kind, team: team.clone(), ..Default::default() }));
        assert!(!matches!(list, Ok(hooks::Ans::List { rows, .. }) if rows.iter().any(|r| r.id == id)), "a member sees it");
        assert!(write(&bob, hooks::Write::Regenerate { kind, id: id.clone(), stamp }).is_err());
        assert!(write(&bob, hooks::Write::Update { kind, id: id.clone(), stamp, values: vec![("display_name", "Mine".into())] }).is_err());
        assert!(write(&bob, hooks::Write::Delete { kind, id: id.clone(), stamp }).is_err());
        assert!(listed(&admin, kind, &team, &id));
    };

    let word = unique();
    let values = |channel: &str| vec![("content_type", "application/json".into()), ("channel", channel.into()), ("trigger_words", format!("{word}\nother")), ("trigger_when", "1".into()), ("callback_urls", url.clone())];
    let create = |channel: &str| write(&admin, hooks::Write::Create { kind: Kind::Outgoing, team: team.clone(), values: values(channel) });
    assert!(create("no-such-channel").is_err(), "a channel that does not exist was accepted");
    let made = create(&channel.name).unwrap().unwrap();
    refused_to_bob(&made);
    let say = |text: &str| bob.send(&channel.id, "", text, &[], &Default::default(), "").unwrap();
    let post = say(&format!("{word}ing now")); // "the first word starts with a trigger word"
    let (json, body) = call();
    assert!(json && body["token"] == made.secret("") && body["post_id"] == post.id && body["text"] == post.message && body["channel_name"] == channel.name, "{}", body["text"]);
    let start = std::time::Instant::now();
    while !alice.posts(&channel.id).unwrap().iter().any(|p| p.message == "on its way") {
        assert!(start.elapsed().as_secs() < 30, "the answer was not posted");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let fresh = regenerate(&made);
    say(&format!("{word} again"));
    assert!(call().1["token"] == fresh.secret("") && fresh.secret("") != made.secret(""));
    delete_hook(&admin, &fresh);

    let values = vec![("trigger", word.clone()), ("url", url.clone()), ("method", "P".into())];
    let made = write(&admin, hooks::Write::Create { kind: Kind::Command, team: team.clone(), values }).unwrap().unwrap();
    refused_to_bob(&made);
    let run = |c: &Client| c.execute_command(&team, &channel.id, "", &format!("/{word} blue")).map_err(|e| e.to_string());
    run(&bob).unwrap();
    let (json, body) = call();
    assert!(!json && body["token"] == made.secret("") && body["command"] == format!("/{word}") && body["text"] == "blue" && body["user_name"] == "bob");
    let fresh = regenerate(&made);
    run(&bob).unwrap();
    assert!(call().1["token"] == fresh.secret("") && fresh.secret("") != made.secret(""));
    delete_hook(&admin, &fresh);
    assert!(calls.try_recv().is_err(), "called once too often");
}

// ---- OAuth apps, plugins, access tokens

fn oauth(c: &Client, req: oauth_apps::Req) -> Result<oauth_apps::Ans, String> {
    oauth_apps::fetch(c, req).map_err(|e| oauth_apps::explain(&e))
}

#[test]
#[ignore = "needs the local test server"]
fn oauth_app_round_trip() {
    use oauth_apps::Write::{Create, Delete, Regenerate, Update};
    const PROVIDER: &str = "ServiceSettings.EnableOAuthServiceProvider";
    let s = Server::get();
    let (admin, bob) = (s.login("admin"), s.login("bob"));
    let _one = global();
    {
        let _undo = set(&admin, PROVIDER, "false");
        assert!(refused(oauth(&admin, crud::Req::List(Default::default())).map(drop), "service provider is turned off"));
    }
    let _undo = set(&admin, PROVIDER, "true");
    assert!(refused(oauth(&bob, crud::Req::List(Default::default())).map(drop), "manage OAuth"));

    let write = |w| match oauth(&admin, crud::Req::Write(Box::new(w)))? {
        crud::Ans::Wrote { row, secret, .. } => Ok::<_, String>((row.map(|r| r.id().to_string()), secret.map(|s| s.0.clone()))),
        crud::Ans::Unsure(e) => Err(format!("unsure: {e}")),
        _ => unreachable!(),
    };
    let values = |name: &str| vec![("name", json!(name)), ("homepage", json!("https://example.com")), ("callback_urls", json!(["https://example.com/a", "https://example.com/b"])), ("description", json!("About"))];
    let (id, secret) = write(Create(values("Integration app"))).unwrap();
    let (id, secret) = (id.unwrap(), secret.expect("the new secret"));
    let gone = |id: &str| admin.raw("DELETE", &format!("/oauth/apps/{id}"), None).map(drop).or_else(|e| if e.to_string().starts_with("404") { Ok(()) } else { Err(e.to_string()) });
    let _undo_app = Undo("a test OAuth app's deletion", || gone(&id));
    let raw = || admin.get_value(&format!("/oauth/apps/{id}")).unwrap();
    let stamp = |v: &Value| v["update_at"].as_i64().unwrap();
    let before = raw();
    assert_eq!(before["client_secret"].as_str(), Some(secret.as_str()));
    let crud::Ans::List { rows, .. } = oauth(&admin, crud::Req::List(Default::default())).unwrap() else { unreachable!() };
    assert!(rows.iter().any(|r| r.id() == id));

    let update = |name: &str| Update { id: id.clone(), stamp: stamp(&before), values: vec![("name", json!(name))] };
    assert!(write(update("Renamed app")).unwrap().1.is_none(), "an edit showed a secret");
    let (after, mut want) = (raw(), before.clone());
    (want["name"], want["update_at"]) = (json!("Renamed app"), after["update_at"].clone());
    assert!(after == want, "the edit changed something else (the secret, a hidden field)");
    assert!(refused(write(update("from an old copy")), "changed on the server after"));

    let fresh = write(Regenerate { id: id.clone(), stamp: stamp(&after) }).unwrap().1.expect("the new secret");
    assert!(fresh != secret && raw()["client_secret"] == fresh.as_str());
    write(Delete { id: id.clone(), stamp: stamp(&raw()) }).unwrap();
    assert!(refused(oauth(&admin, crud::Req::Detail(id.clone())).map(drop), "404"));

    // a public client gets no secret
    let mut public = values("Public integration app");
    public.push(("is_public", json!(true)));
    let (public_id, none) = write(Create(public)).unwrap();
    gone(&public_id.unwrap()).unwrap();
    assert!(none.is_none());

    // one that registered itself: without a homepage or an owner, and an edit leaves what the form does not show
    let _undo = patch(&admin, "ServiceSettings", json!({"EnableDynamicClientRegistration": true}));
    let name = unique();
    let register = json!({"client_name": name, "redirect_uris": ["http://127.0.0.1:9/callback"]});
    assert_eq!(outsider(&format!("{}/api/v4/oauth/apps/register", s.url), Some(register)), 201);
    let all = admin.get_value("/oauth/apps?page=0&per_page=200").unwrap();
    let before = all.as_array().unwrap().iter().find(|a| a["name"] == name.as_str()).expect("the registered app").clone();
    let id = before["id"].as_str().unwrap().to_string();
    let _undo_registered = Undo("a registered OAuth app's deletion", || gone(&id));
    assert!(before["is_dynamically_registered"] == true && before["creator_id"] == "" && before["homepage"] == "");
    write(Update { id: id.clone(), stamp: stamp(&before), values: vec![("description", json!("Looked at"))] }).unwrap();
    let (after, mut want) = (admin.get_value(&format!("/oauth/apps/{id}")).unwrap(), before);
    (want["description"], want["update_at"]) = (json!("Looked at"), after["update_at"].clone());
    assert_eq!(after, want);
    write(Delete { id: id.clone(), stamp: stamp(&after) }).unwrap();
}

/// The server-wide switches of the Plugin Management page, each alone and put back.
#[test]
#[ignore = "needs the local test server"]
fn plugin_switches() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    // compose.yaml sets these two, so that nothing is ever downloaded
    let before = load(&admin).unwrap();
    for path in ["PluginSettings.AutomaticPrepackagedPlugins", "PluginSettings.EnableRemoteMarketplace"] {
        assert!(before.locked(path) && typed(&before, path, "true").is_empty(), "{path}");
    }
    let raw = || admin.get_value("/config").unwrap()["PluginSettings"].clone();
    let was = raw();
    for key in ["Enable", "RestrictUnauthenticatedWebappPlugins", "RequirePluginSignature", "EnableMarketplace"] {
        let path = PAGES.iter().flat_map(|p| p.1).map(|f| f.path).find(|p| p.strip_prefix("PluginSettings.") == Some(key)).unwrap();
        let on = was[key].as_bool().unwrap();
        {
            let _undo = set(&admin, path, if on { "false" } else { "true" });
            let mut want = was.clone();
            want[key] = json!(!on);
            assert_eq!(raw(), want, "{key}");
        }
        assert_eq!(raw(), was, "{key} was not put back");
    }
}

#[test]
#[ignore = "needs the local test server"]
fn access_tokens_and_their_longest_life() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.EnableUserAccessTokens", "true");
    let _undo_max = set(&admin, "ServiceSettings.MaximumPersonalAccessTokenLifetimeDays", "0");
    let count = || match config::fetch(&admin, config::Req::CountTokens).unwrap() {
        config::Ans::Tokens(n) => n,
        _ => unreachable!(),
    };
    assert_eq!(count(), 0, "without a maximum no token breaks it");
    let create = |expires_at| my(&admin, MyAct::TokenCreate { description: "integration test".into(), expires_at }).map(|d| match d {
        Done::Token { token, endless } => (Client::from_token(&s.url, &token.0).unwrap(), endless),
        _ => unreachable!(),
    });
    let listed = || match security::perform(&admin, security::Req::Tokens) {
        Reply::Tokens(r) => r.unwrap(),
        _ => unreachable!(),
    };
    let old: Vec<String> = listed().into_iter().map(|t| t.id).collect();
    let _undo_tokens = Undo("a test's access tokens", || match security::perform(&admin, security::Req::Tokens) {
        Reply::Tokens(r) => r?.iter().filter(|t| !old.contains(&t.id)).try_for_each(|t| my(&admin, MyAct::TokenRevoke(t.id.clone())).map(drop)),
        _ => unreachable!(),
    });

    let (endless, _) = create(0).unwrap();
    let id = listed().into_iter().find(|t| !old.contains(&t.id)).expect("the new token").id;
    assert!(endless.me().is_ok());
    my(&admin, MyAct::TokenDisable(id.clone())).map(drop).unwrap();
    assert!(refused(endless.me(), "401") && listed().iter().any(|t| t.id == id && !t.active));
    my(&admin, MyAct::TokenEnable(id.clone())).map(drop).unwrap();
    assert!(endless.me().is_ok());
    let (gone, _) = create(0).unwrap();
    let other = listed().into_iter().find(|t| t.id != id && !old.contains(&t.id)).expect("the second token").id;
    my(&admin, MyAct::TokenRevoke(other.clone())).map(drop).unwrap();
    assert!(refused(gone.me(), "401") && endless.me().is_ok() && listed().iter().all(|t| t.id != other), "a deleted token still works");

    save(&admin, "ServiceSettings.MaximumPersonalAccessTokenLifetimeDays", "2").unwrap();
    assert!(refused(create(0).map(drop), "400"), "a token that never expires was made in spite of the maximum");
    let (short, never) = create(now_ms() + 86_400_000).unwrap();
    assert!(never.is_none() && short.me().is_ok(), "the server ignored the expiry");
    // (tokens of bots that other runs left count too)
    let n = count();
    assert!(n >= 1);
    let revoke = |shown| config::fetch(&admin, config::Req::RevokeTokens(shown));
    assert!(refused(revoke(n - 1).map(drop), "More tokens would be revoked"));
    assert!(endless.me().is_ok());
    assert!(matches!(revoke(n), Ok(config::Ans::Revoked(Some(m))) if m == n));
    assert!(count() == 0 && refused(endless.me(), "401") && short.me().is_ok());
}

#[test]
#[ignore = "needs the local test server"]
fn multi_factor_sign_in_and_its_removal() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.EnableMultifactorAuthentication", "true");
    let me = person(&s);
    let Ok(Done::Mfa(secret, qr)) = my(&me.c, MyAct::MfaSetup) else { panic!("no secret") };
    assert!(qr.is_some(), "the QR picture could not be read");
    let login = |code: &str| Client::login(&s.url, &me.name, &me.password, code);
    assert!(refused(my(&me.c, MyAct::MfaActivate(Secret("000000".into()))).map(drop), "401"));
    my(&me.c, MyAct::MfaActivate(Secret(totp(&secret.0)))).map(drop).unwrap();
    assert!(refused(login(""), "401"));
    change(&admin, &me.id, Act::RemoveMfa).0.unwrap();
    assert!(login("").is_ok(), "removing it did not help");

    // on again, and off by myself
    let Ok(Done::Mfa(secret, _)) = my(&me.c, MyAct::MfaSetup) else { panic!("no secret") };
    my(&me.c, MyAct::MfaActivate(Secret(totp(&secret.0)))).map(drop).unwrap();
    assert!(refused(login(""), "401"));
    my(&me.c, MyAct::MfaRemove).map(drop).unwrap();
    assert!(login("").is_ok(), "turning it off did not help");
}

/// The code an authenticator shows now (RFC 6238); python has the HMAC that the app does not need.
fn totp(secret: &str) -> String {
    use std::io::Write;
    const CODE: &str = "import base64,hmac,struct,sys,time
h=hmac.new(base64.b32decode(sys.stdin.read()),struct.pack('>Q',int(time.time())//30),'sha1').digest()
o=h[-1]&15
print('%06d'%((struct.unpack('>I',h[o:o+4])[0]&0x7fffffff)%1000000),end='')";
    let mut p = std::process::Command::new("python3").args(["-I", "-c", CODE]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    p.stdin.take().unwrap().write_all(secret.as_bytes()).unwrap();
    String::from_utf8(p.wait_with_output().unwrap().stdout).unwrap()
}

// ---- more settings and permissions

#[test]
#[ignore = "needs the local test server"]
fn every_setting_of_the_pages_exists() {
    let s = Server::get();
    let now = load(&s.login("admin")).unwrap();
    let missing: Vec<&str> = PAGES.iter().flat_map(|p| p.1).filter(|f| now.text(f).is_none()).map(|f| f.path).collect();
    // of newer servers: the page says "not available"
    assert_eq!(missing, ["ThemeSettings.DefaultFollowOSAppearance", "ThemeSettings.DefaultLightTheme", "ThemeSettings.DefaultDarkTheme"]);
}

#[test]
#[ignore = "needs the local test server"]
fn theme_settings() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let text = |path: &str| PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).and_then(|f| load(&admin).unwrap().text(f)).unwrap();
    for (path, to) in [("ThemeSettings.AllowCustomThemes", "false"), ("ThemeSettings.AllowedThemes", "denim\nonyx"), ("ThemeSettings.DefaultTheme", "onyx"), ("ServiceSettings.MinimumDesktopAppVersion", "1.0.0")] {
        let was = text(path);
        {
            let _undo = set(&admin, path, to);
            assert_eq!(text(path), to, "{path}");
        }
        assert_eq!(text(path), was, "{path} was not put back");
    }
}

/// The two switches of the Posts page, as the app reads them from the client's configuration.
#[test]
#[ignore = "needs the local test server"]
fn latex_settings_reach_the_app() {
    let s = Server::get();
    let (admin, bob) = (s.login("admin"), s.login("bob"));
    let _one = global();
    let _undo = set(&admin, "ServiceSettings.EnableLatex", "true");
    let _undo_inline = set(&admin, "ServiceSettings.EnableInlineLatex", "true");
    let seen = || { let c = bob.caps(); (c.latex, c.inline_latex) };
    assert_eq!(seen(), (true, true));
    // a message as another person's app gets it, drawn by the helper program
    let alice = s.login("alice");
    let (_, channel) = room(&alice, &bob);
    alice.send(&channel.id, "", "so $x^5$ is, not $5 and $6\n\n```latex\n\\frac{1}{2}\n```", &[], &Default::default(), "").unwrap();
    let text = bob.posts(&channel.id).unwrap().into_iter().find(|p| p.message.starts_with("so ")).expect("post").message;
    crate::settings::set_view(&crate::settings::Settings { show_latex: Some(true), ..Default::default() });
    let ctx = eframe::egui::Context::default();
    crate::latex::enable(&ctx, true, true);
    let (_, inline) = crate::latex::prepare(&ctx, &text, &Default::default());
    assert_eq!(inline.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["$x^5$"]);
    let code = text.split("```latex\n").nth(1).unwrap().trim_end_matches('`');
    let (until, mut drawn) = (std::time::Instant::now() + std::time::Duration::from_secs(60), false);
    while !drawn {
        assert!(std::time::Instant::now() < until, "not drawn: is matterless-latex built (server.sh does it)?");
        ctx.run_ui(Default::default(), |ui| {
            crate::latex::tick(ui.ctx(), false);
            // (not `&&`: both are asked for)
            drawn = crate::latex::block(ui, "latex", code, 400.0) & crate::latex::uri(ui, &inline[0].1).is_some();
        }).textures_delta.clear();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::latex::forget(&ctx);
    save(&admin, "ServiceSettings.EnableInlineLatex", "false").unwrap();
    assert_eq!(seen(), (true, false));
    save(&admin, "ServiceSettings.EnableInlineLatex", "true").unwrap();
    save(&admin, "ServiceSettings.EnableLatex", "false").unwrap();
    assert_eq!(seen(), (false, false), "inline formulas need both");
}

#[test]
#[ignore = "needs the local test server"]
fn connection_tests_and_database() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let run = |action, typed: &[(&'static str, &str)]| {
        let now = load(&admin).unwrap();
        let find = |path: &str| PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).expect("a setting on a page");
        let changes = typed.iter().map(|(path, to)| Change { field: find(path), was: now.text(find(path)).unwrap(), to: Secret(to.to_string()) }).collect();
        config::fetch(&admin, env_actions::ask("", action, &now, changes)?.1).map(drop)
    };
    // nothing listens on these ports of the container
    const S3: [(&str, &str); 5] = [("FileSettings.DriverName", "amazons3"), ("FileSettings.AmazonS3Endpoint", "127.0.0.1:9"), ("FileSettings.AmazonS3Bucket", "test"), ("FileSettings.AmazonS3AccessKeyId", "key"), ("FileSettings.AmazonS3SSL", "false")];
    let typed = [&S3[..], &[("FileSettings.AmazonS3SecretAccessKey", "typed")]].concat();
    let mail = [("EmailSettings.SMTPServer", "127.0.0.1"), ("EmailSettings.SMTPPort", "9")];
    let before = admin.get_value("/config").unwrap();
    run(Action::TestFiles, &[]).unwrap(); // its own disk
    assert!(refused(run(Action::TestFiles, &typed), "Unable to authenticate against the file storage"));
    // Mattermost 12.2.1 ignores what was typed and tests its saved mail server, port 10025 (newer source does not; mtl-nf4s)
    assert!(refused(run(Action::TestEmail, &mail), ":10025: connect: connection refused"));
    run(Action::RecycleDb, &[]).unwrap();
    assert!(admin.me().is_ok() && admin.get_value("/config").unwrap() == before, "a test was saved");
}

/// A stand-in for S3 on this computer, which the server in the container calls: after `wait` it says the bucket is there, but only to a request
/// signed with `secret` (AWS Signature Version 4). Its endpoint.
fn s3(secret: &'static str, wait: std::time::Duration) -> String {
    use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};
    use sha2::{Digest, Sha256};
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let url = testhttp::serve(usize::MAX, move |r| {
        std::thread::sleep(wait);
        let header = |name: &str| r.head.iter().filter_map(|h| h.split_once(": ")).find(|h| h.0.eq_ignore_ascii_case(name)).map_or("", |h| h.1);
        let auth = header("authorization");
        let part = |name: &str| auth.split_once(name).and_then(|p| p.1.split(',').next()).unwrap_or("");
        let (scope, signed) = (part("Credential=").split_once('/').map_or("", |c| c.1), part("SignedHeaders="));
        let (method, target) = r.line.split_once(' ').unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let headers: String = signed.split(';').map(|n| format!("{n}:{}\n", header(n))).collect();
        let request = format!("{method}\n{path}\n{query}\n{headers}\n{signed}\n{}", header("x-amz-content-sha256"));
        let key = scope.split('/').fold(format!("AWS4{secret}").into_bytes(), |k, part| sign(&Key::new(HMAC_SHA256, &k), part.as_bytes()).as_ref().to_vec());
        let text = format!("AWS4-HMAC-SHA256\n{}\n{scope}\n{}", header("x-amz-date"), hex(&Sha256::digest(request)));
        if part("Signature=") != hex(sign(&Key::new(HMAC_SHA256, &key), text.as_bytes()).as_ref()) {
            return testhttp::answer(403, "<Error><Code>SignatureDoesNotMatch</Code></Error>");
        }
        testhttp::answer(200, if query.starts_with("location") { "<LocationConstraint>us-east-1</LocationConstraint>" } else { "" })
    });
    format!("{MAIL_HOST}:{}", url.rsplit(':').next().unwrap())
}

#[test]
#[ignore = "needs the local test server"]
fn a_file_storage_test_succeeds_with_the_typed_and_the_saved_secret_and_fails_after_30_s() {
    use std::time::{Duration, Instant};
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    const KEY: &str = "FileSettings.AmazonS3SecretAccessKey";
    let run = |endpoint: &str, secret: Option<&str>| {
        let now = load(&admin).unwrap();
        let mut set = vec![("FileSettings.DriverName", "amazons3"), ("FileSettings.AmazonS3Endpoint", endpoint), ("FileSettings.AmazonS3Bucket", "test"), ("FileSettings.AmazonS3AccessKeyId", "key"), ("FileSettings.AmazonS3SSL", "false")];
        set.extend(secret.map(|to| (KEY, to)));
        let changes = set.iter().flat_map(|(path, to)| typed(&now, path, to)).collect();
        config::fetch(&admin, env_actions::ask("", Action::TestFiles, &now, changes)?.1).map(drop)
    };
    let quick = s3("typed-secret", Duration::ZERO);
    run(&quick, Some("typed-secret")).unwrap();
    assert!(run(&quick, Some("wrong")).is_err(), "the stand-in took any secret");

    // the saved one: the page shows a mask, the test sends it, and the server puts its own back
    assert_eq!(admin.get_value("/config").unwrap()["FileSettings"]["AmazonS3SecretAccessKey"], "", "a saved S3 secret would be lost");
    let _undo = Undo(KEY, || admin.raw("PUT", "/config/patch", Some(json!({"FileSettings": {"AmazonS3SecretAccessKey": ""}}))).map(drop).map_err(|e| e.to_string()));
    save(&admin, KEY, "saved-secret").unwrap();
    assert_ne!(admin.get_value("/config").unwrap()["FileSettings"]["AmazonS3SecretAccessKey"], "saved-secret", "not masked");
    run(&s3("saved-secret", Duration::ZERO), None).unwrap();

    let slow = s3("saved-secret", Duration::from_secs(35));
    let start = Instant::now();
    let why = run(&slow, None).expect_err("a test that took too long passed");
    assert!(why.contains("timeout") && (30..35).contains(&start.elapsed().as_secs()), "{why} after {:?}", start.elapsed());
}

#[test]
#[ignore = "needs the local test server"]
fn permission_defaults_and_reset() {
    let s = Server::get();
    let admin = s.login("admin");
    alone(); // the members' role is everyone's
    let scheme = system_scheme();
    let shown = || match schemes::fetch(&admin, schemes::Req::Roles(Box::new(system_scheme())))? {
        schemes::Ans::Roles(_, _, roles) => Ok::<_, String>(roles),
        _ => unreachable!(),
    };
    let save = |changes: &Changes| {
        let plan = edit::plan(&scheme, &shown()?, changes);
        if plan.is_empty() { Ok(()) } else { schemes::fetch(&admin, schemes::Req::SaveRoles(plan)).map(drop) }
    };
    let (before, start) = (roles(&admin), shown().unwrap());
    for column in 0..edit::COLUMNS.len() {
        let r = edit::reset(&scheme, &start, column);
        assert!(r.0.is_empty() && r.1.is_empty(), "the server's defaults for {} differ from the app's: {r:?}", edit::COLUMNS[column]);
    }
    // team admins: no other test depends on what they may do beyond members
    let flip = |column: usize, keep: &dyn Fn(&str) -> bool| -> Changes {
        edit::EDITABLE.iter().filter(|e| keep(e.0)).map(|e| ((column, e.0), !edit::has(&scheme, &start, column, e.0))).collect()
    };
    let mut changes = flip(3, &|p| p.contains("_bookmark_") || ["delete_others_posts", "invite_guest"].contains(&p));
    assert_eq!(changes.len(), 10);
    changes.extend(flip(1, &|p| p.ends_with("_custom_group") || p == "manage_custom_group_members"));
    // of the server's later versions; and guests and channel admins, of whom there are none in the tests or who lose nothing they use
    let later = flip(1, &|p| ["playbook_", "run_"].iter().any(|k| p.starts_with(k)) || p.ends_with("_agent") || ["manage_shared_channels", "manage_secure_connections", "manage_others_outgoing_webhooks", "manage_others_slash_commands", "bypass_incoming_webhook_channel_lock"].contains(&p));
    assert_eq!(later.len(), 23);
    changes.extend(later);
    changes.extend(flip(0, &|p| ["edit_file_attachment", "create_private_channel"].contains(&p)));
    changes.extend(flip(2, &|p| ["manage_private_channel_banner", "manage_public_channel_banner"].contains(&p)));
    // (who may create a playbook is a right in the team, so the page does not offer it to a playbook's admins)
    let playbooks = flip(4, &|p| ["playbook_", "run_"].iter().any(|k| p.starts_with(k)) && !["playbook_public_create", "playbook_private_create"].contains(&p));
    assert_eq!(playbooks.len(), 14);
    changes.extend(playbooks);
    {
        let back: Changes = changes.iter().map(|(k, on)| (*k, !on)).collect();
        let _undo = Undo("the team admins' and members' roles", || save(&back));
        save(&changes).unwrap();
        let now = shown().unwrap();
        let lost: Vec<_> = changes.iter().filter(|&(&(column, perm), &on)| edit::has(&scheme, &now, column, perm) != on).collect();
        assert!(lost.is_empty(), "the server did not take every permission: {lost:?}");
        // each column's reset asks for exactly the way back
        for column in 0..edit::COLUMNS.len() {
            let (reset, withheld) = edit::reset(&scheme, &shown().unwrap(), column);
            assert!(withheld.is_empty() && reset == back.iter().filter(|c| c.0.0 == column).map(|(k, v)| (*k, *v)).collect());
            save(&reset).unwrap();
        }
        assert!(roles(&admin) == before, "the reset did not lead back to the defaults");
    }
    // a name the server does not know: the whole role is refused (so the page offers none)
    let role = admin.get_value("/roles/name/playbook_member").unwrap();
    let put = |perms: Value| admin.raw("PUT", &format!("/roles/{}/patch", role["id"].as_str().unwrap()), Some(json!({"permissions": perms}))).map(drop).map_err(|e| e.to_string());
    {
        let _undo = Undo("the playbook members' role", || put(role["permissions"].clone()));
        let mut perms = role["permissions"].as_array().unwrap().clone();
        perms.push(json!("no_such_permission"));
        assert!(refused(put(perms.into()), "4"));
    }
    assert!(roles(&admin) == before);
}

#[test]
#[ignore = "needs the local test server"]
fn team_override_schemes() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let write = |w| schemes::fetch(&admin, schemes::Req::Team(w)).map(|a| if let schemes::Ans::Team(id) = a { id } else { unreachable!() });
    let list = || match schemes::fetch(&admin, schemes::Req::Schemes).unwrap() {
        schemes::Ans::Schemes(l) => l,
        _ => unreachable!(),
    };
    // should a server allow it after all
    let _undo = Undo("a test scheme's deletion", || {
        let v = admin.get_value("/schemes?scope=team&page=0&per_page=60").map_err(|e| e.to_string())?;
        let made = v.as_array().into_iter().flatten().filter(|s| s["display_name"] == "Integration scheme").filter_map(|s| s["id"].as_str());
        made.into_iter().try_for_each(|id| admin.raw("DELETE", &format!("/schemes/{id}"), None).map(drop).map_err(|e| e.to_string()))
    });
    // the free Entry licence has none: nothing is created, and the page says why
    let e = write(SchemeWrite::Create(["Integration scheme".into(), "About".into()])).unwrap_err();
    assert!(e.starts_with("Nothing was changed.") && e.contains("licence that includes them") && e.contains("501 Not Implemented"), "{e}");
    assert!(list().is_empty());
    // taking a team off a scheme needs none
    let team = admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    assert_eq!(write(SchemeWrite::Assign { team, from: String::new(), to: String::new(), stamp: 0 }), Ok(String::new()));
}

/// Everything the server sends by email, to a mail server of this test.
#[test]
#[ignore = "needs the local test server"]
fn mails_and_their_links() {
    let s = Server::get();
    let (admin, me) = (s.login("admin"), person(&s));
    alone(); // a required email check would keep the others' new users from signing in
    let (port, inbox) = mailbox();
    let _undo_host = set(&admin, "EmailSettings.SMTPServer", MAIL_HOST);
    let _undo_port = set(&admin, "EmailSettings.SMTPPort", &port.to_string());
    let post = |path: &str, body: Value| outsider(&format!("{}/api/v4{path}", s.url), Some(body));

    // the console's test, with the saved settings
    let run = |action| config::fetch(&admin, env_actions::ask("", action, &load(&admin).unwrap(), vec![]).unwrap().1).map(drop);
    run(Action::TestEmail).unwrap();
    mail(&inbox, &admin.me().unwrap().email);

    // password reset
    let address = me.c.me().unwrap().email;
    change(&admin, &me.id, Act::ResetEmail).0.unwrap();
    let next = password();
    let reset = json!({"token": token_in(&mail(&inbox, &address), "token="), "new_password": next});
    assert_eq!((post("/users/password/reset", reset.clone()), post("/users/password/reset", reset)), (200, 400), "the link does not work once");
    let login = |password: &str| Client::login(&s.url, &me.name, password, "");
    assert!(refused(login(&me.password), "401"));
    let mine = login(&next).unwrap(); // (the reset ended the other sessions)

    // a new address counts only once its link was followed
    let undo_verify = set(&admin, "EmailSettings.RequireEmailVerification", "true");
    let new = format!("{}@example.net", me.name);
    let Ok(Done::Me(now, note)) = my(&mine, MyAct::Email { email: new.clone(), password: Secret(next) }) else { panic!("the email was not changed") };
    assert!(now.email == address && note.starts_with("Check the new address"));
    assert_eq!(post("/users/email/verify", json!({"token": token_in(&mail(&inbox, &new), "token=")})), 200);
    drop(undo_verify);
    assert_eq!(mine.me().unwrap().email, new);

    // invitations, until they are cancelled
    let team = crate::teamdlg::run(&admin, "", &crate::teamdlg::TeamReq::Create(json!({"name": unique(), "display_name": "Invitations", "type": "I"}))).unwrap()["id"].as_str().unwrap().to_string();
    let _undo_team = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{team}"), None).map(drop).map_err(|e| e.to_string()));
    let guest = unique();
    let to = format!("{guest}@example.com");
    let invite = || crate::teamdlg::run(&admin, &team, &crate::teamdlg::TeamReq::Invite(vec![to.clone()]));
    assert!(invite().is_err(), "invitations by email are off");
    let _undo_invites = set(&admin, "ServiceSettings.EnableEmailInvitations", "true");
    let sign_up = |token: &str| post(&format!("/users?t={token}"), json!({"email": to, "username": guest, "password": password()}));
    invite().unwrap();
    let old = token_in(&mail(&inbox, &to), "&t=");
    run(Action::InvalidateInvites).unwrap();
    assert_eq!(sign_up(&old), 404, "a cancelled invitation still works");
    invite().unwrap();
    assert_eq!(sign_up(&token_in(&mail(&inbox, &to), "&t=")), 201);
    let id = admin.search_users(&guest).unwrap().into_iter().find(|u| u.username == guest).expect("the new user").id;
    off(&admin, &id).unwrap();
}

/// The services a signed-out app offers. The free Entry licence includes GitLab; a sign-in needs a real provider.
#[test]
#[ignore = "needs the local test server"]
fn single_sign_on_services_offered() {
    let s = Server::get();
    let admin = s.login("admin");
    let _one = global();
    let offered = || crate::sso::providers(&Client::public_config(&s.url).unwrap().1).into_iter().map(|p| (p.label, p.path)).collect::<Vec<_>>();
    assert!(offered().is_empty());
    let _undo = patch(&admin, "GitLabSettings", json!({"Enable": true, "Id": "test", "Secret": "test", "AuthEndpoint": "http://127.0.0.1:9/", "TokenEndpoint": "http://127.0.0.1:9/", "UserAPIEndpoint": "http://127.0.0.1:9/", "ButtonText": "Our GitLab"}));
    assert_eq!(offered(), [("Our GitLab".to_string(), "/oauth/gitlab/login")]);
}
