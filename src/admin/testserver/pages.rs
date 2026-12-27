// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console's lists, figures and settings, used in the whole app as an administrator does.

use super::console::{click, console, shows};
use super::*;
use crate::testserver::device::{Device, rest, until};
use eframe::egui;

/// Finds one row of a list by the search box and opens it.
fn open_row(d: &mut [Device; 1], hint: &str, term: &str, one: &str, row: &str) {
    click(d, hint);
    d[0].replace(term);
    click(d, "Search");
    shows(d, one);
    click(d, row);
    shows(d, "‹ Back to");
    shows(d, "Actions");
}

/// Types into the box to the right of this label (the console's own boxes have no other name on screen).
fn beside(d: &mut [Device; 1], label: &str, text: &str) {
    let at = d[0].all(label).pop().unwrap_or_else(|| panic!("no {label:?}"));
    let half = d[0].width(label) / 2.0;
    d[0].press(at + egui::vec2(half + 30.0, 0.0));
    d[0].replace(text);
}

/// Until the page has its answer.
fn settled(d: &mut [Device; 1]) {
    let start = std::time::Instant::now();
    while d[0].texts().iter().any(|t| t == "Working…" || t == "Loading…") {
        assert!(start.elapsed().as_secs() < 60, "no answer: {:?}", d[0].texts());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The buttons of one member's row.
fn on_row(d: &mut [Device; 1], name: &str, button: &str) {
    let y = d[0].all(&format!("@{name}")).pop().expect("the member's row").y;
    let at = d[0].all(button).into_iter().find(|p| (p.y - y).abs() < 14.0).unwrap_or_else(|| panic!("no {button:?} on the row"));
    d[0].press(at);
}

#[test]
#[ignore = "needs the local test server"]
fn a_user_is_found_and_changed_on_the_users_page() {
    let Some(s) = Server::get() else { return };
    let (admin, me) = (s.login("admin"), person(&s));
    let user = || admin.get_value(&format!("/users/{}", me.id)).unwrap();
    let is = |d: &mut [Device; 1], what: &str, ok: &dyn Fn(&Value) -> bool| {
        until(d, what, |_| ok(&user()));
        settled(d);
    };
    let mut d = console(&s, "users");
    open_row(&mut d, "Search name, username or email", &me.name, "1 found", "In Test");

    click(&mut d, "Deactivate…");
    click(&mut d, "Cancel");
    rest(&mut d, 1.0);
    assert!(user()["delete_at"] == 0, "deactivated without the answer");
    click(&mut d, "Deactivate…");
    click(&mut d, "Deactivate");
    is(&mut d, "a deactivated user", &|u| u["delete_at"].as_i64() > Some(0));
    shows(&mut d, "Deactivated.");
    assert!(refused(me.c.me(), "401"));
    click(&mut d, "Activate…");
    click(&mut d, "Activate");
    is(&mut d, "an active user", &|u| u["delete_at"] == 0);

    let second = password();
    beside(&mut d, "Temporary password", &second);
    click(&mut d, "Set password…");
    d[0].type_in(&format!("Type {} to confirm", me.name), &me.name);
    click(&mut d, "Set password");
    shows(&mut d, "Password set.");
    let now = Client::login(&s.url, &me.name, &second, "").expect("the new password");
    assert!(refused(Client::login(&s.url, &me.name, &me.password, ""), "401"));

    click(&mut d, "Revoke all sessions…");
    click(&mut d, "Revoke sessions");
    shows(&mut d, "Sessions revoked.");
    assert!(refused(now.me(), "401"));

    // a role: only with the name typed
    click(&mut d, "Choose a role");
    click(&mut d, "System admin");
    click(&mut d, "Give role…");
    d[0].type_in(&format!("Type {} to confirm", me.name), "somebody");
    d[0].click("Give role");
    rest(&mut d, 1.0);
    assert!(user()["roles"] == "system_user", "given without the name");
    d[0].type_in(&format!("Type {} to confirm", me.name), &me.name);
    click(&mut d, "Give role");
    is(&mut d, "an administrator", &|u| u["roles"].as_str().unwrap().contains("system_admin"));
    click(&mut d, "Take away System admin…");
    d[0].type_in(&format!("Type {} to confirm", me.name), &me.name);
    click(&mut d, "Take role away");
    is(&mut d, "a plain member", &|u| u["roles"] == "system_user");
}

#[test]
#[ignore = "needs the local test server"]
fn a_team_and_a_channel_are_changed_on_their_pages() {
    let Some(s) = Server::get() else { return };
    let (admin, me) = (s.login("admin"), person(&s));
    let name = unique();
    let team = admin.raw("POST", "/teams", Some(json!({"name": name, "display_name": format!("Team {name}"), "type": "I"}))).unwrap()["id"].as_str().unwrap().to_string();
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{team}"), None).map(drop).map_err(|e| e.to_string()));
    let channel = admin.create_channel(&team, &format!("c-{name}"), &format!("Channel {name}"), "", false).unwrap().id;
    for (page, path, hint, title) in [("teams", format!("/teams/{team}"), "Search team name", format!("Team {name}")), ("channels", format!("/channels/{channel}"), "Search name or purpose", format!("Channel {name}"))] {
        let teams = page == "teams";
        let object = || admin.get_value(&path).unwrap();
        let web = object()["name"].as_str().unwrap().to_string();
        let mut d = console(&s, page);
        open_row(&mut d, hint, &title, "Showing 1 to 1", &title);
        let is = |d: &mut [Device; 1], what: &str, ok: &dyn Fn(&Value) -> bool| {
            until(d, what, |_| ok(&object()));
            settled(d);
        };
        if teams {
            click(&mut d, "Make open…");
            click(&mut d, "Make open");
            is(&mut d, "an open team", &|v| v["allow_open_invite"] == true);
            click(&mut d, "Make invite-only…");
            click(&mut d, "Make invite-only");
            is(&mut d, "a closed team", &|v| v["allow_open_invite"] == false);
            beside(&mut d, "Allowed email domains", "example.com");
            click(&mut d, "Save domains…");
            click(&mut d, "Save domains");
            is(&mut d, "the domains", &|v| v["allowed_domains"] == "example.com");
        } else {
            click(&mut d, "Make private…");
            click(&mut d, "Make private");
            is(&mut d, "a private channel", &|v| v["type"] == "P");
            click(&mut d, "Make public…");
            d[0].type_in(&format!("Type {web} to confirm"), &web);
            click(&mut d, "Make public");
            is(&mut d, "a public channel", &|v| v["type"] == "O");
        }
        // a member: in, admin, not admin, out (the team keeps them: the channel's member has to be in it)
        let member = |key: &str| admin.get_value(&format!("{path}/members/{}", me.id)).ok().map(|m| m[key].clone());
        let is_member = |d: &mut [Device; 1], what: &str, ok: &dyn Fn() -> bool| {
            until(d, what, |_| ok());
            settled(d);
        };
        beside(&mut d, "Username", &me.name);
        click(&mut d, "Add member…");
        click(&mut d, "Add");
        is_member(&mut d, "a member", &|| member("scheme_user") == Some(json!(true)));
        shows(&mut d, &format!("@{}", me.name));
        on_row(&mut d, &me.name, "Make admin…");
        click(&mut d, "Make admin");
        rest(&mut d, 1.0);
        assert!(member("scheme_admin") == Some(json!(false)), "an admin without the typed name");
        d[0].type_in(&format!("Type {} to confirm", me.name), &me.name);
        click(&mut d, "Make admin");
        is_member(&mut d, "an admin", &|| member("scheme_admin") == Some(json!(true)));
        on_row(&mut d, &me.name, "Remove admin…");
        click(&mut d, "Remove admin");
        is_member(&mut d, "a plain member", &|| member("scheme_admin") == Some(json!(false)));
        if !teams {
            on_row(&mut d, &me.name, "Remove…");
            click(&mut d, "Remove");
            is_member(&mut d, "nobody", &|| member("scheme_user").is_none());
        }
        click(&mut d, "Archive…");
        d[0].type_in(&format!("Type {web} to confirm"), &web);
        click(&mut d, "Archive");
        is(&mut d, "archived", &|v| v["delete_at"].as_i64() > Some(0));
        click(&mut d, "Restore…");
        click(&mut d, "Restore");
        is(&mut d, "restored", &|v| v["delete_at"] == 0);
    }
}

/// The value beside (or under) a name on a page of figures.
fn figure(d: &mut [Device; 1], name: &str) -> i64 {
    let at = d[0].all(name).pop().unwrap_or_else(|| panic!("no {name:?} in {:?}", d[0].texts()));
    let near = |p: egui::Pos2| p.y > at.y && p.y - at.y < 40.0 && (p.x - at.x).abs() < 90.0;
    d[0].texts().into_iter().filter_map(|t| t.parse::<i64>().ok().map(|n| (t, n))).find_map(|(t, n)| d[0].all(&t).into_iter().any(near).then_some(n)).unwrap_or_else(|| panic!("no number under {name:?}"))
}

#[test]
#[ignore = "needs the local test server"]
fn the_figures_and_the_log_are_the_servers() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let seen = || {
        let v = admin.get_value("/analytics/old?name=standard").unwrap();
        ["channel_open_count", "team_count"].map(|name| v.as_array().unwrap().iter().find(|r| r["name"] == name).unwrap()["value"].as_f64().unwrap() as i64)
    };
    // other tests make and archive some meanwhile: between the counts before and after, but for what was made and archived in between
    let low = seen();
    let mut d = console(&s, "site_stats");
    shows(&mut d, "Public channels");
    let shown = [figure(&mut d, "Public channels"), figure(&mut d, "Teams")];
    let high = seen();
    for i in 0..2 {
        assert!((low[i].min(high[i]) - 3..=low[i].max(high[i]) + 3).contains(&shown[i]), "{low:?} {shown:?} {high:?}");
    }
    click(&mut d, "Load advanced statistics");
    shows(&mut d, "Incoming webhooks");
    click(&mut d, "Load charts");
    shows(&mut d, "Posts per day");

    // a team nobody else writes in: two channels of its own and mine. The page opens on the first one by name: later runs sort before earlier ones
    let (name, title) = (unique(), format!("{:020}", u64::MAX - now_ms() as u64));
    let team = admin.raw("POST", "/teams", Some(json!({"name": name, "display_name": title, "type": "I"}))).unwrap()["id"].as_str().unwrap().to_string();
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{team}"), None).map(drop).map_err(|e| e.to_string()));
    for (n, private) in [("a", false), ("b", true), ("c", true), ("d", true)] {
        admin.create_channel(&team, &format!("{n}-{name}"), n, "", private).unwrap();
    }
    d[0].app.admin.open = Some("team_stats");
    shows(&mut d, "Newest users");
    shows(&mut d, &title);
    assert_eq!([figure(&mut d, "Public channels"), figure(&mut d, "Private channels")], [3, 3]);
    shows(&mut d, "1 (1 active)");

    d[0].app.admin.open = Some("edition");
    let version = admin.get_value("/config/client?format=old").unwrap()["Version"].as_str().unwrap().to_string();
    shows(&mut d, &version);
    d[0].app.admin.open = Some("workspace");
    shows(&mut d, "Refresh");
    let flag = admin.get_value("/config").unwrap()["FeatureFlags"].as_object().unwrap().keys().next().unwrap().clone();
    d[0].app.admin.open = Some("flags");
    shows(&mut d, &flag);

    // a line I cause is found in the log, by its words and its level
    let word = unique();
    admin.raw("POST", "/logs", Some(json!({"level": "ERROR", "message": format!("test {word}")}))).unwrap();
    d[0].app.admin.open = Some("logs");
    shows(&mut d, "Level");
    let line = format!("test {word}");
    let start = std::time::Instant::now();
    // (the server writes its log a moment later)
    while !d[0].texts().iter().any(|t| t.contains(&line)) {
        assert!(start.elapsed().as_secs() < 60, "not in the log: {:?}", d[0].texts());
        if d[0].all("Search the whole log").is_empty() { d[0].click(&word) } else { d[0].click("Search the whole log") }
        d[0].replace(&word);
        d[0].click("Search");
        settled(&mut d);
    }
    // the download is the same log (a test's Downloads folder is a scratch one)
    click(&mut d, "Download log file");
    let start = std::time::Instant::now();
    let path = loop {
        if let Some(t) = d[0].texts().into_iter().find_map(|t| t.strip_prefix("Saved to ").map(String::from)) { break t }
        assert!(start.elapsed().as_secs() < 60, "{:?}", d[0].texts());
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(std::fs::read_to_string(&path).unwrap().contains(&word));
    std::fs::remove_file(path).unwrap();
}

/// Settings that disturb nobody while they are different ("!": the other way round), page by page. The others are either in a test of their own, need
/// a restart, or would stop the tests that run beside this one (sign-in, collapsed threads, custom emoji) or make the server call outside (diagnostics, notices).
const HARMLESS: &[(&str, &[(&str, &str)])] = &[
    ("web_server", &[("ServiceSettings.ReadTimeout", "400"), ("ServiceSettings.MaximumPayloadSizeBytes", "400000"), ("ServiceSettings.ManagedResourcePaths", "shared")]),
    ("database", &[("SqlSettings.AnalyticsQueryTimeout", "400"), ("ServiceSettings.MinimumHashtagLength", "4")]),
    ("file_storage", &[("FileSettings.ExtractContent", "!"), ("FileSettings.ExtractContentTimeout", "9")]),
    ("smtp", &[("EmailSettings.SMTPServerTimeout", "12")]),
    ("push", &[("TeamSettings.MaxNotificationsPerChannel", "900")]),
    ("rate_limiting", &[("RateLimitSettings.PerSec", "500"), ("RateLimitSettings.MemoryStoreSize", "20000"), ("RateLimitSettings.VaryByUser", "!")]),
    ("logging", &[("LogSettings.FileJson", "!"), ("LogSettings.ConsoleJson", "!")]),
    ("sessions", &[("ServiceSettings.SessionLengthMobileInHours", "700"), ("ServiceSettings.SessionCacheInMinutes", "11")]),
    ("performance", &[("MetricsSettings.ListenAddress", ":8068")]),
    ("developer", &[("ServiceSettings.EnableClientPerformanceDebugging", "!")]),
    ("customization", &[("TeamSettings.SiteName", "Test site"), ("TeamSettings.CustomDescriptionText", "A test"), ("SupportSettings.HelpLink", "https://help.example.com"), ("SupportSettings.EnableAskCommunityLink", "!"), ("SupportSettings.ReportAProblemType", "hidden"), ("ServiceSettings.EnableTutorial", "!")]),
    ("localization", &[("LocalizationSettings.AvailableLocales", "en,de")]),
    ("users_teams", &[("TeamSettings.MaxUsersPerTeam", "60000"), ("TeamSettings.EnableUserDeactivation", "!"), ("TeamSettings.UserStatusAwayTimeout", "400"), ("ServiceSettings.DeleteAccountLink", "https://bye.example.com")]),
    ("notifications", &[("EmailSettings.FeedbackName", "Test"), ("EmailSettings.FeedbackOrganization", "Nowhere 1"), ("SupportSettings.SupportEmail", "help@example.com"), ("EmailSettings.EnablePreviewModeBanner", "!")]),
    ("banner", &[("AnnouncementSettings.EnableBanner", "!"), ("AnnouncementSettings.BannerText", "Tests\nare running"), ("AnnouncementSettings.BannerColor", "#112233"), ("AnnouncementSettings.AllowBannerDismissal", "!")]),
    ("emoji", &[("ServiceSettings.EnableEmojiPicker", "!")]),
    ("posts", &[("ServiceSettings.UniqueEmojiReactionLimitPerPost", "60"), ("ServiceSettings.EnableSVGs", "!"), ("ServiceSettings.RestrictLinkPreviews", "example.net"), ("ServiceSettings.PersistentNotificationMaxCount", "7"), ("DisplaySettings.CustomURLSchemes", "git\nsmb")]),
    ("files", &[("FileSettings.EnableMobileUpload", "!"), ("FileSettings.EnableMobileDownload", "!")]),
    ("signup", &[("TeamSettings.EnableOpenServer", "!"), ("ServiceSettings.EnableEmailInvitations", "!")]),
    ("password", &[("PasswordSettings.MinimumLength", "9"), ("PasswordSettings.EnableForgotLink", "!")]),
    ("integrations", &[("ServiceSettings.OutgoingIntegrationRequestsTimeout", "40"), ("ServiceSettings.EnablePostIconOverride", "!")]),
    ("gif", &[("ServiceSettings.EnableGifPicker", "!")]),
    ("cors", &[("ServiceSettings.CorsExposedHeaders", "X-Test"), ("ServiceSettings.CorsDebug", "!")]),
    ("experimental", &[("ExperimentalSettings.LinkMetadataTimeoutMilliseconds", "6000"), ("ExperimentalSettings.DisableAppBar", "!"), ("ExperimentalSettings.EnableWatermark", "!"), ("ExperimentalSettings.UsersStatusAndProfileFetchingPollIntervalMilliseconds", "4000")]),
];

#[test]
#[ignore = "needs the local test server"]
fn settings_of_every_page_are_saved_and_read_back() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let whole = || admin.get_value("/config").unwrap();
    // one save per page, as its button sends it; nothing else of the whole configuration may move
    let save_all = |page: &str, values: &[(&'static str, String)]| -> Result<(), String> {
        let fields = PAGES.iter().find(|p| p.0 == page).expect("a page").1;
        let edits = values.iter().map(|(k, v)| (*k, Secret(v.clone()))).collect();
        let changes = config::changes(&load(&admin)?, fields, &edits)?;
        if changes.is_empty() {
            return Ok(());
        }
        match config::fetch(&admin, config::Req::Save(changes))? {
            config::Ans::Saved(Some(_), ignored) if ignored.is_empty() => Ok(()),
            _ => Err("not applied".into()),
        }
    };
    let before = whole();
    let now = load(&admin).unwrap();
    let text = |l: &Loaded, path: &str| PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).and_then(|f| l.text(f)).unwrap_or_else(|| panic!("no {path}"));
    for (page, list) in HARMLESS {
        let was: Vec<(&'static str, String)> = list.iter().map(|(k, _)| (*k, text(&now, k))).collect();
        let to: Vec<(&'static str, String)> = list.iter().zip(&was).map(|((k, v), w)| (*k, if *v == "!" { (w.1 != "true").to_string() } else { v.to_string() })).collect();
        assert!(was.iter().zip(&to).all(|(w, t)| w.1 != t.1), "{page}: a value is the same as before: {was:?}");
        let mut want = before.clone();
        {
            let _undo = Undo("the settings of a page", || save_all(page, &was));
            save_all(page, &to).unwrap_or_else(|e| panic!("{page}: {e}"));
            let (there, read) = (whole(), load(&admin).unwrap());
            for (k, v) in &to {
                assert_eq!(text(&read, k), *v, "{k}");
                let (section, key) = k.split_once('.').unwrap();
                assert!(there[section][key] != before[section][key], "{k} is the same on the server");
                want[section][key] = there[section][key].clone();
            }
            assert!(there == want, "{page}: another setting moved");
        }
    }
    assert!(whole() == before, "not everything was put back");
}
