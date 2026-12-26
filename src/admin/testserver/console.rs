// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console's pages in the whole app: settings the server refuses, secrets, the brand image, plugins.

use super::*;
use crate::testserver::device::{Device, rest, until};
use crate::{settings::Settings, store::Config};
use eframe::egui;

/// The console of `admin` on this page, as high as the page is.
pub(super) fn console(s: &Server, page: &'static str) -> [Device; 1] {
    let mut d = [Device::with(&s.url, &s.login("admin"), Config { settings: Settings { show_admin_preview: true, ..Default::default() }, ..Default::default() })];
    d[0].size = egui::vec2(1280.0, 3000.0);
    until(&mut d, "my permissions", |d| d[0].app.admin_entry());
    d[0].app.open_admin();
    d[0].app.admin.open = Some(page);
    d
}

/// Waits for a text in the window.
#[track_caller]
pub(super) fn shows(d: &mut [Device; 1], what: &str) {
    let start = std::time::Instant::now();
    while !d[0].texts().iter().any(|t| t.contains(what)) {
        assert!(start.elapsed().as_secs() < 60, "no {what:?} in {:?}", d[0].texts());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A click on this text, once it is there.
#[track_caller]
pub(super) fn click(d: &mut [Device; 1], what: &str) {
    let start = std::time::Instant::now();
    while d[0].all(what).is_empty() && start.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    d[0].click(what);
}

/// "Save changes...", the question with its word, and the page's answer.
#[track_caller]
fn save_page(d: &mut [Device; 1], answer: &str) {
    click(d, "Save changes...");
    d[0].type_in("Type APPLY to confirm", "APPLY");
    click(d, "Save changes");
    shows(d, answer);
}

/// `mmctl --local` in the container: what no administrator can do or see through the API.
fn mmctl(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("docker").args(["exec", "matterless-testserver-mattermost-1", "/mattermost/bin/mmctl", "--local"]).args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).trim().into()) } else { Err(String::from_utf8_lossy(&out.stderr).into()) }
}

/// The headers and text of an answer to `c` (or to nobody) outside `/api/v4`; `body`: a POST.
fn ask(url: &str, c: Option<&Client>, headers: &[(&str, &str)], body: Option<Value>) -> (u16, HashMap<String, String>, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(60))).build().into();
    let auth = c.map(|c| ("Authorization", format!("Bearer {}", c.token())));
    let headers = || headers.iter().map(|h| (h.0, h.1.to_string())).chain(auth.clone());
    let mut r = match body {
        Some(b) => headers().fold(agent.post(url), |r, h| r.header(h.0, h.1)).send_json(b),
        None => headers().fold(agent.get(url), |r, h| r.header(h.0, h.1)).call(),
    }
    .expect("an answer");
    let head = r.headers().iter().map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string())).collect();
    (r.status().as_u16(), head, r.body_mut().read_to_string().unwrap_or_default())
}

#[test]
#[ignore = "needs the local test server"]
fn a_refused_setting_is_named_and_told_beside_its_box() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let before = admin.get_value("/config").unwrap();
    let long = "x".repeat(31);
    for (path, bad) in [
        ("ServiceSettings.ListenAddress", ""), ("ServiceSettings.ConnectionSecurity", "x"), ("ServiceSettings.WebserverMode", "x"),
        ("ServiceSettings.MinimumDesktopAppVersion", "x"), ("ServiceSettings.OutgoingIntegrationRequestsTimeout", "0"), ("ServiceSettings.DCRRedirectURIAllowlist", "x"),
        ("ServiceSettings.MaximumPersonalAccessTokenLifetimeDays", "-1"), ("ServiceSettings.CollapsedThreads", "x"), ("ServiceSettings.ThreadAutoFollow", "false"),
        ("ServiceSettings.PersistentNotificationMaxCount", "0"), ("ServiceSettings.PersistentNotificationIntervalMinutes", "0"),
        ("ServiceSettings.PersistentNotificationMaxRecipients", "0"), ("SqlSettings.ConnMaxLifetimeMilliseconds", "-1"), ("SqlSettings.ConnMaxIdleTimeMilliseconds", "-1"),
        ("FileSettings.DriverName", "x"), ("FileSettings.Directory", ""), ("FileSettings.ExtractContentTimeout", "-1"), ("EmailSettings.ConnectionSecurity", "x"),
        ("EmailSettings.EmailBatchingBufferSize", "0"), ("EmailSettings.EmailBatchingInterval", "1"), ("EmailSettings.EmailNotificationContentsType", "x"),
        ("EmailSettings.FeedbackEmail", "x"), ("EmailSettings.ReplyToAddress", "x"), ("SupportSettings.SupportEmail", "x"), ("RateLimitSettings.MemoryStoreSize", "0"),
        ("TeamSettings.SiteName", long.as_str()), ("TeamSettings.MaxNotificationsPerChannel", "0"), ("TeamSettings.RestrictDirectMessage", "x"),
        ("TeamSettings.TeammateNameDisplay", "x"), ("TeamSettings.LockProfileFieldsForEmailUsers", "x"), ("TeamSettings.UserStatusAwayTimeout", "0"),
        ("LocalizationSettings.AvailableLocales", "de"), ("DisplaySettings.CustomURLSchemes", "1x"), ("ExperimentalSettings.LinkMetadataTimeoutMilliseconds", "0"), ("LogSettings.FileLevel", "x"),
    ] {
        let r = config::fetch(&admin, config::Req::Save(typed(&load(&admin).unwrap(), path, bad)));
        assert!(matches!(&r, Ok(config::Ans::Refused(p, e)) if *p == path && e.starts_with("400")), "{path} was not refused, or for another setting");
    }

    let mut d = console(&s, "password");
    shows(&mut d, "Save changes...");
    const BOX: &str = "Minimum password length (5 to 72)";
    d[0].type_in(BOX, "3");
    save_page(&mut d, "Nothing was saved.");
    let why = |t: &String| t.contains("Minimum password length must be");
    assert_eq!(d[0].texts().iter().filter(|t| why(t)).count(), 2, "above the page and beside the box");
    let text = d[0].texts().into_iter().find(|t| why(t) && !t.contains("Nothing was saved.")).expect("the reason alone");
    let (label, told, next) = (d[0].all(BOX)[0], d[0].all(&text)[0], d[0].all("Require a lowercase letter")[0]);
    assert!(label.y < told.y && told.y < next.y, "{label:?} {told:?} {next:?}");
    d[0].type_in(BOX, "4");
    assert!(d[0].all(&text).is_empty(), "it is told until the box is edited");
    assert!(admin.get_value("/config").unwrap() == before, "a refused setting was saved");
}

#[test]
#[ignore = "needs the local test server"]
fn a_saved_secret_is_emptied_and_the_others_stay() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    const PATH: &str = "EmailSettings.SMTPPassword";
    // (never printed, so no assert_eq)
    let salt = || mmctl(&["config", "get", "FileSettings.PublicLinkSalt"]).unwrap();
    let (before, salt_before) = (admin.get_value("/config").unwrap(), salt());
    assert!(before["EmailSettings"]["SMTPPassword"] == "" && salt_before.len() > 30 && !salt_before.contains("**"));
    let _undo = Undo(PATH, || mmctl(&["config", "set", PATH, ""]).map(drop));
    let secret = unique();
    save(&admin, PATH, &secret).unwrap();
    assert!(mmctl(&["config", "get", PATH]).unwrap() == format!("\"{secret}\""), "it was not stored");

    let mut d = console(&s, "smtp");
    shows(&mut d, "Set. Leave empty to keep it.");
    click(&mut d, "Empty it");
    shows(&mut d, "Will be emptied when you save.");
    click(&mut d, "Save changes...");
    shows(&mut d, "EmailSettings.SMTPPassword: emptied");
    click(&mut d, "Cancel");
    save_page(&mut d, "Saved.");
    shows(&mut d, "Not set. Leave empty to keep it.");
    assert_eq!(mmctl(&["config", "get", PATH]).unwrap(), "\"\"");
    assert!(salt() == salt_before && admin.get_value("/config").unwrap() == before, "another setting changed too");
}

#[test]
#[ignore = "needs the local test server"]
fn the_brand_image_is_uploaded_shown_and_removed() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    assert!(admin.brand_image().unwrap().is_none(), "this server has one, which could not be put back");
    let _undo = Undo("the brand image", || if admin.brand_image().map_err(|e| e.to_string())?.is_some() { admin.raw("DELETE", "/brand/image", None).map(drop).map_err(|e| e.to_string()) } else { Ok(()) });
    let file = std::env::temp_dir().join(format!("matterless-brand-{}.png", unique()));
    image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 30, 255])).save(&file).unwrap();
    let mut d = console(&s, "customization");
    shows(&mut d, "None, or the server could not read it.");
    d[0].app.brand_picked(file.clone()); // (what the file dialog answers)
    click(&mut d, "Upload");
    shows(&mut d, "The brand image was replaced.");
    let start = std::time::Instant::now();
    while d[0].texts().iter().any(|t| t == "Reading..." || t.starts_with("None, or")) {
        assert!(start.elapsed().as_secs() < 30, "the picture is not shown");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!d[0].texts().iter().any(|t| t.starts_with("There is one, but")));
    // on the sign-in page of the web app, for anybody
    let web = || ask(&format!("{}/api/v4/brand/image", s.url), None, &[], None).0;
    assert_eq!(web(), 200);
    let kept = image::load_from_memory(&admin.brand_image().unwrap().unwrap()).unwrap().to_rgba8();
    assert_eq!((kept.dimensions(), kept.get_pixel(20, 10).0), ((40, 20), [200, 30, 30, 255]));
    click(&mut d, "Remove brand image...");
    d[0].type_in("Type REMOVE to confirm", "REMOVE");
    click(&mut d, "Remove");
    shows(&mut d, "The brand image was removed.");
    shows(&mut d, "None, or the server could not read it.");
    assert_eq!(web(), 404);
    std::fs::remove_file(file).unwrap();
}

/// What the restart hint says of these is true: saved, they change nothing until the server starts again. (That they work after a restart, and
/// that the metrics settings apply at once, was tried by hand: docs/testing.md.)
#[test]
#[ignore = "needs the local test server"]
fn settings_with_the_restart_hint_do_nothing_before_it() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let page = ask(&s.url, None, &[], None).2;
    let script = page.split('"').find(|p| p.starts_with("/static/") && p.ends_with(".js")).expect("a script of the web app").to_string();
    let packed = |accept| {
        let file = ask(&format!("{}{script}", s.url), None, &[("Accept-Encoding", accept)], None).1;
        // (ureq takes the encoding away with the header when it unpacks: the length is what differs)
        (file.get("content-encoding").cloned(), file.get("content-length").cloned())
    };
    // the names of all headers: the rate limit and CORS add some
    let seen = || {
        let ping = ask(&format!("{}/api/v4/system/ping", s.url), None, &[("Origin", "https://a.example.com")], None).1;
        (packed("gzip"), ping.into_keys().collect::<std::collections::BTreeSet<_>>())
    };
    let before = seen();
    // the probe sees a change where there is one: an unpacked file, and a header of a setting that needs no restart
    assert_ne!(packed("identity"), before.0);
    let strict = |on: bool| admin.raw("PUT", "/config/patch", Some(json!({"ServiceSettings": {"TLSStrictTransport": on}}))).map(drop).map_err(|e| e.to_string());
    {
        let _undo = Undo("the strict transport header", || strict(false));
        strict(true).unwrap();
        assert_eq!(seen().1.difference(&before.1).collect::<Vec<_>>(), ["strict-transport-security"]);
    }
    assert_eq!(seen(), before);
    for (path, to) in [("ServiceSettings.WebserverMode", "uncompressed"), ("RateLimitSettings.Enable", "true"), ("ServiceSettings.AllowCorsFrom", "https://a.example.com")] {
        assert!(config::needs_restart(&typed(&load(&admin).unwrap(), path, to)), "{path}");
        let _undo = set(&admin, path, to);
        assert_eq!(seen(), before, "{path}");
    }
}

#[test]
#[ignore = "needs the local test server"]
fn a_server_that_restricts_its_administrators() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    const SWITCH: &str = "ExperimentalSettings.RestrictSystemAdmin";
    // nobody can take it back through the API
    let _undo = Undo(SWITCH, || mmctl(&["config", "set", SWITCH, "false"]).map(drop));
    mmctl(&["config", "set", SWITCH, "true"]).unwrap();
    let before = admin.get_value("/config").unwrap();
    // the server says yes and keeps the old value: the page must not say "Saved."
    let ask = |path, to: &str| match config::fetch(&admin, config::Req::Save(typed(&load(&admin).unwrap(), path, to))).unwrap() {
        config::Ans::Saved(Some(_), ignored) => ignored,
        _ => panic!("{path}: no answer"),
    };
    for (path, to, label) in [("EmailSettings.SMTPServer", "mail.example.com", "SMTP server"), ("ServiceSettings.ReadTimeout", "301", "Read timeout (seconds)"), ("FileSettings.MaxFileSize", "104857601", "Maximum file size (bytes)")] {
        assert_eq!(ask(path, to), [label]);
    }
    assert!(admin.get_value("/config").unwrap() == before);
    {
        let _undo = set(&admin, "TeamSettings.CustomDescriptionText", "still allowed");
    }
    for action in [Action::ReloadConfig, Action::PurgeCaches, Action::RecycleDb, Action::TestSiteUrl, Action::NewSalt] {
        let (_, req) = env_actions::ask("", action, &load(&admin).unwrap(), vec![]).unwrap();
        assert!(config::fetch(&admin, req).is_err(), "{action:?} was allowed");
    }
}

/// `null`, not `{}`: here for somebody who may see none of it; an administrator gets it from a server without any such setting.
#[test]
#[ignore = "needs the local test server"]
fn no_setting_from_the_environment_reads_as_none_locked() {
    let Some(s) = Server::get() else { return };
    let env = s.login("bob").get_json("/config/environment").unwrap();
    assert!(env.is_null(), "{env}");
    let now = Loaded::new(s.login("admin").get_value("/config").unwrap(), env);
    assert!(!PAGES.iter().flat_map(|p| p.1).any(|f| now.locked(f.path)));
}

// ---- plugins: those the server's image brings along; none is downloaded

const EXPORT: &str = "com.mattermost.plugin-channel-export";
const HOLD: &str = "com.mattermost.plugin-legal-hold";
const SURVEY: &str = "com.mattermost.user-survey";

/// Installs one from the image, not running; it is stopped and removed when the result is dropped. Hold `global()`.
fn install<'a>(admin: &'a Client, id: &'static str) -> Undo<impl FnMut() -> Result<(), String> + 'a> {
    let call = |method, path: &str| admin.raw(method, path, None).map(drop).or_else(|e| if e.to_string().starts_with("404") { Ok(()) } else { Err(e.to_string()) });
    let gone = move || call("POST", &format!("/plugins/{id}/disable")).and_then(|()| call("DELETE", &format!("/plugins/{id}")));
    let undo = Undo(id, gone);
    admin.raw("POST", "/plugins/marketplace", Some(json!({"id": id}))).unwrap();
    call("POST", &format!("/plugins/{id}/disable")).unwrap(); // (one that is switched on in the server's settings starts at once)
    undo
}

fn state(admin: &Client, id: &str) -> Option<i64> {
    let all = admin.get_value("/plugins/statuses").unwrap();
    all.as_array().unwrap().iter().find(|p| p["plugin_id"] == id).map(|p| p["state"].as_i64().unwrap())
}

#[test]
#[ignore = "needs the local test server"]
fn plugins_are_listed_started_stopped_and_removed() {
    let Some(s) = Server::get() else { return };
    let (admin, bob) = (s.login("admin"), s.login("bob"));
    let _one = global();
    let team = admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let command = || bob.commands(&team).unwrap().as_array().unwrap().iter().any(|c| c["trigger"] == "export");
    let _undo = install(&admin, EXPORT);
    let _undo_hold = install(&admin, HOLD);
    let mut d = console(&s, "plugins");
    shows(&mut d, "Channel Export");
    assert!(d[0].all("Not running").len() == 2 && !command());

    click(&mut d, "Channel Export");
    click(&mut d, "Enable…");
    click(&mut d, "Enable");
    shows(&mut d, "Enabled. The status says whether it runs. (plugin Channel Export)");
    assert_eq!(d[0].all("Running").len(), 1, "the status is right as soon as the change is told");
    assert!(state(&admin, EXPORT) == Some(2) && command(), "its slash command is offered");
    click(&mut d, "Disable…");
    click(&mut d, "Disable");
    shows(&mut d, "Disabled. (plugin Channel Export)");
    assert!(d[0].all("Not running").len() == 1 && state(&admin, EXPORT) == Some(0) && !command());

    // removed, and installed again from the image
    let remove = |d: &mut [Device; 1]| {
        click(d, "Remove…");
        click(d, "Remove"); // not without its name
        assert_eq!(state(&admin, EXPORT), Some(0));
        d[0].type_in("Type Channel Export to confirm", "Channel Export");
        click(d, "Remove");
        shows(d, "Removed. (plugin Channel Export)");
    };
    remove(&mut d);
    shows(&mut d, "Legal Hold Plugin");
    assert!(d[0].all("Channel Export").is_empty() && state(&admin, EXPORT).is_none());
    drop(install(&admin, EXPORT));

    // one that cannot start: why, and it can be switched off
    click(&mut d, "Legal Hold Plugin");
    click(&mut d, "Enable…");
    click(&mut d, "Enable");
    shows(&mut d, "this plugin requires an Enterprise license");
    assert!(d[0].all("Failed to start").len() == 1 && d[0].all("Enable…").is_empty());
    click(&mut d, "Disable…");
    click(&mut d, "Disable");
    shows(&mut d, "Disabled. (plugin Legal Hold Plugin)");
    assert_eq!((d[0].all("Not running").len(), state(&admin, HOLD)), (1, Some(0)));
}

#[test]
#[ignore = "needs the local test server"]
fn all_plugins_are_switched_off_and_on_while_the_page_is_open() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let _undo_plugin = install(&admin, EXPORT);
    admin.raw("POST", &format!("/plugins/{EXPORT}/enable"), None).unwrap();
    let _undo = set(&admin, "PluginSettings.Enable", "true");
    let mut d = console(&s, "plugins");
    shows(&mut d, "Channel Export");
    click(&mut d, "Server-wide plugin settings");
    shows(&mut d, "Enable plugins");
    rest(&mut d, 0.5); // (it unfolds)
    click(&mut d, "Enable plugins");
    save_page(&mut d, "Plugins are turned off on this server (PluginSettings.Enable)");
    let answer = plugins::fetch(&admin, crud::Req::List(Default::default())).map(drop).map_err(|e| plugins::explain(&e));
    assert!(refused(answer, "Plugins are turned off on this server") && d[0].all("Channel Export").is_empty());
    click(&mut d, "Enable plugins");
    save_page(&mut d, "Channel Export");
    until(&mut d, "running again", |_| state(&admin, EXPORT) == Some(2));
    click(&mut d, "Refresh");
    shows(&mut d, "Running");
}

/// What the switch "Restrict plugins available before login" does.
#[test]
#[ignore = "needs the local test server"]
fn plugins_are_named_before_login_only_without_the_restriction() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let _undo_plugin = install(&admin, SURVEY);
    admin.raw("POST", &format!("/plugins/{SURVEY}/enable"), None).unwrap();
    let named = || ask(&format!("{}/api/v4/plugins/webapp", s.url), None, &[], None).2.contains(SURVEY);
    let _undo = set(&admin, "PluginSettings.RestrictUnauthenticatedWebappPlugins", "true");
    assert!(!named());
    let _undo_off = set(&admin, "PluginSettings.RestrictUnauthenticatedWebappPlugins", "false");
    assert!(named());
}

/// The Playbooks plugin does what the permissions page says.
#[test]
#[ignore = "needs the local test server"]
fn playbook_permissions_are_obeyed_by_the_plugin() {
    let Some(s) = Server::get() else { return };
    let (admin, bob) = (s.login("admin"), s.login("bob"));
    let _one = global();
    let _undo_plugin = install(&admin, "playbooks");
    admin.raw("POST", "/plugins/playbooks/enable", None).unwrap();
    let (team, me) = (admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id, bob.me().unwrap().id);
    let post = |path: &str, body: Value| {
        let (status, _, text) = ask(&format!("{}/plugins/playbooks/api/v0/{path}", s.url), Some(&bob), &[], Some(body));
        (status, serde_json::from_str::<Value>(&text).unwrap_or_default())
    };
    let create = || post("playbooks", json!({"title": "Integration playbook", "team_id": team, "public": true, "create_public_playbook_run": true, "reminder_timer_default_seconds": 3600, "checklists": [], "members": [{"user_id": me, "roles": ["playbook_member"]}]}));
    let (status, made) = create();
    assert_eq!(status, 201, "{made}");
    let run = || post("runs", json!({"name": "Integration run", "owner_user_id": me, "team_id": team, "playbook_id": made["id"]}));

    let scheme = system_scheme();
    let shown = || match schemes::fetch(&admin, schemes::Req::Roles(Box::new(system_scheme())))? {
        schemes::Ans::Roles(_, _, roles) => Ok::<_, String>(roles),
        _ => unreachable!(),
    };
    let allow = |what: &'static str, on: bool| schemes::fetch(&admin, schemes::Req::SaveRoles(edit::plan(&scheme, &shown()?, &Changes::from([((1, what), on)])))).map(drop);
    let before = roles(&admin);
    {
        let _undo = Undo("who may create playbooks", || allow("playbook_public_create", true));
        allow("playbook_public_create", false).unwrap();
        assert_eq!(create().0, 403);
    }
    {
        let _undo = Undo("who may start runs", || allow("run_create", true));
        allow("run_create", false).unwrap();
        assert_eq!(run().0, 403);
    }
    assert!(roles(&admin) == before, "the roles were not put back");
    let (status, started) = run();
    assert_eq!(status, 201, "{started}");
    admin.archive_channel(started["channel_id"].as_str().unwrap()).unwrap();
}
