// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: what belongs to my account and must be the same on each of my devices (custom status, time zone, theme, a muted category),
//! and a new secret for an access token.

use super::device::{Device, rest, until};
use super::*;
use crate::a11y::contrast;
use crate::categories::CatAct;
use crate::custom_status::{Clear, now_unix, set_body};
use crate::settings::{Settings, Theme, pal};
use crate::store::Config;

#[test]
#[ignore = "needs the local test server"]
fn a_custom_status_is_seen_everywhere_until_it_ends() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let mut all = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c), Device::new(&s.url, &s.login("bob"))];
    let shown = |d: &Device| (if d.app.my_id() == me.id { d.app.my_custom() } else { d.app.custom_of(&me.id) }).cloned();
    let everywhere = |all: &mut [Device], want: Option<&str>| until(all, &format!("custom status {want:?} everywhere"), |d| d.iter().all(|d| shown(d).map(|c| c.text).as_deref() == want));
    let (lunch, short) = (format!("lunch {}", unique()), format!("short {}", unique()));

    // in the window: a text, and when it ends
    all[0].app.open_cstat_dialog();
    rest(&mut all, 0.3);
    all[0].type_in("", &lunch);
    all[0].click("Today");
    all[0].click("30 minutes");
    all[0].click("Set status");
    everywhere(&mut all, Some(&lunch));
    let left = |d: &Device| shown(d).unwrap().expires.expect("an end") - now_unix();
    assert!(all.iter().all(|d| (1700..=1800).contains(&left(d))), "{:?}", all.iter().map(left).collect::<Vec<_>>());
    until(&mut all, "the window closed", |d| !d[0].app.cstat_modal()); // (the live event can come before the answer)
    assert!(all[0].app.status.is_empty(), "{}", all[0].app.status);
    all[1].app.clear_custom();
    everywhere(&mut all, None);
    assert!(crate::custom_status::from_props(&me.c.get_value("/users/me").unwrap()["props"]).is_none());

    // one that ends by itself: nobody tells the apps
    let end = now_unix() + 8;
    all[1].app.cmd(Cmd::SetCustom(set_body("calendar", &short, Clear::At(end), &crate::dates::now()).unwrap()));
    everywhere(&mut all, Some(&short));
    everywhere(&mut all, None);
    assert!(now_unix() >= end);

    // the other device offers both again, the newest first, and so does one that starts now
    let recent = |d: &mut Device| {
        d.app.open_cstat_dialog();
        rest(std::slice::from_mut(d), 0.3);
        d.texts().into_iter().filter(|t| t.contains(&lunch) || t.contains(&short)).collect::<Vec<_>>()
    };
    let listed = recent(&mut all[0]);
    assert!(listed.len() == 2 && listed[0].contains(&short) && listed[1].contains(&lunch), "{listed:?}");
    assert_eq!(recent(&mut Device::new(&s.url, &me.c)), listed);
    all[0].click(&listed[1]);
    all[0].click("Set status");
    everywhere(&mut all, Some(&lunch));
}

#[test]
#[ignore = "needs the local test server"]
fn the_time_zone_of_the_account_is_saved_and_followed() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let mut all = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c)];
    let follow = |all: &mut [Device], want: Option<&str>| {
        let zone = want.and_then(crate::dates::zone);
        until(all, &format!("time zone {want:?} on both"), |d| d.iter().all(|d| d.app.me.as_ref().unwrap().timezone.chosen == zone));
    };
    let stored = || me.c.get_value("/users/me").unwrap()["timezone"].clone();
    all[0].app.patch_notify("timezone", "Asia/Tokyo");
    follow(&mut all, Some("Asia/Tokyo"));
    assert!(stored()["useAutomaticTimezone"] == "false" && stored()["manualTimezone"] == "Asia/Tokyo", "{}", stored());
    // changed in the web app
    let web = json!({"timezone": {"useAutomaticTimezone": "false", "automaticTimezone": "Europe/Paris", "manualTimezone": "America/New_York"}});
    me.c.raw("PUT", "/users/me/patch", Some(web)).unwrap();
    follow(&mut all, Some("America/New_York"));
    all[1].app.patch_notify("timezone", "");
    follow(&mut all, None);
    assert_eq!(stored()["useAutomaticTimezone"], "true");
    assert!(Device::new(&s.url, &me.c).app.me.unwrap().timezone.chosen.is_none());
}

#[test]
#[ignore = "needs the local test server"]
fn the_theme_of_the_account_is_drawn_and_can_be_read() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let on = || Config { settings: Settings { account_theme: true, ..Default::default() }, ..Default::default() };
    let mut d = [Device::with(&s.url, &me.c, on())];
    let team = d[0].app.team_id().unwrap().to_string();
    // as the web app writes it
    let pref = |name: &str, value: &str| json!([{"user_id": me.id, "category": "theme", "name": name, "value": value}]);
    let put = |name: &str, value: Value| drop(me.c.raw("PUT", "/users/me/preferences", Some(pref(name, &value.to_string()))).unwrap());
    let becomes = |d: &mut [Device; 1], want: Theme| until(d, "the theme of the account", |d| d[0].app.look().0 == want);
    let readable = |d: &mut Device| {
        d.frame(vec![]);
        let p = pal();
        for (what, c) in [("text", p.text), ("body", p.body), ("muted", p.muted), ("link", p.accent)] {
            for bg in [p.ground, p.panel] {
                assert!(contrast(c, bg) >= 4.5, "{what} is {:.2}:1", contrast(c, bg));
            }
        }
    };
    put("", json!({"type": "Onyx", "sidebarBg": "#202228"}));
    becomes(&mut d, Theme::Onyx);
    // colours nobody can read, on dark and on light
    for (bg, text) in [("#101418", "#181c20"), ("#ffffff", "#f0f0f0")] {
        put("", json!({"type": "custom", "sidebarBg": bg, "sidebarText": text, "centerChannelBg": bg, "centerChannelColor": text, "linkColor": text, "buttonBg": text, "buttonColor": bg}));
        until(&mut d, "the colours of the account", |d| matches!(d[0].app.look(), (Theme::Custom, Some(c)) if c.is_dark() == (bg != "#ffffff")));
        readable(&mut d[0]);
    }
    // one of the open team comes first, also after a new start, and the common one comes back when it is gone
    put(&team, json!({"type": "Quartz"}));
    becomes(&mut d, Theme::Quartz);
    let mut fresh = [Device::with(&s.url, &me.c, on())];
    becomes(&mut fresh, Theme::Quartz);
    me.c.raw("POST", "/users/me/preferences/delete", Some(pref(&team, ""))).unwrap();
    becomes(&mut d, Theme::Custom);
    readable(&mut d[0]);
}

#[test]
#[ignore = "needs the local test server"]
fn a_muted_category_mutes_its_channels_on_both_devices() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, inside) = room(&alice, &bob);
    let (_, outside) = room(&alice, &bob);
    [&inside, &outside].iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    let made = me.c.post_value(&format!("/users/{}/teams/{team}/channels/categories", me.id), json!({"user_id": me.id, "team_id": team, "display_name": "Quiet", "type": "custom", "channel_ids": [inside.id]})).unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let on = || Device::with(&s.url, &me.c, Config { settings: Settings { server_categories: Some(true), ..Default::default() }, ..Default::default() });
    let mut all = [on(), on()];
    let category = |d: &Device| d.app.cats.list.iter().find(|c| c.id == id).map(|c| c.muted);
    until(&mut all, "the category", |d| d.iter().all(|d| category(d) == Some(false)));
    for on in [true, false] {
        all[usize::from(!on)].app.cats_apply(CatAct::Mute(id.clone()));
        until(&mut all, "the category and its channel, muted or not", |d| d.iter().all(|d| category(d) == Some(on) && d.app.fav.muted.contains(&inside.id) == on && d.app.props_of(&inside.id).mark_mentions_only == on));
        rest(&mut all, 1.0);
        for d in &all {
            assert!(category(d) == Some(on) && !d.app.fav.muted.contains(&outside.id) && d.app.status.is_empty(), "{}", d.app.status);
        }
        assert_eq!((me.c.my_notify_props(&inside.id).unwrap().mark_mentions_only, me.c.my_notify_props(&outside.id).unwrap().mark_mentions_only), (on, false));
    }
}

#[test]
#[ignore = "needs the local test server"]
fn a_token_gets_a_new_secret_but_not_from_an_app_that_signed_in_with_one() {
    let Some(s) = Server::get() else { return };
    let (admin, me) = (s.login("admin"), person(&s));
    let _one = global();
    let _undo = crate::admin::testserver::set(&admin, "ServiceSettings.EnableUserAccessTokens", "true");
    admin.raw("PUT", &format!("/users/{}/roles", me.id), Some(json!({"roles": "system_user system_user_access_token"}))).unwrap();
    let make = |what: &str, expires_at| match my(&me.c, Act::TokenCreate { description: what.into(), expires_at }).unwrap() {
        Done::Token { token, .. } => Client::from_token(&s.url, &token.0).unwrap(),
        _ => unreachable!(),
    };
    let (old, other) = (make("robot", now_ms() + 86_400_000), make("other", 0));
    let listed = || match security::perform(&me.c, security::Req::Tokens) {
        Reply::Tokens(Ok(mut t)) => {
            t.sort_by(|a, b| a.id.cmp(&b.id)); // the server gives no order
            t
        }
        _ => panic!("no list of tokens"),
    };
    let before = listed();
    let open = |d: &mut [Device; 1]| {
        d[0].app.open_security();
        rest(d, 0.5);
        d[0].click("Access tokens");
        until(d, "list", |_| true);
        rest(d, 1.0);
    };
    let mut d = [Device::new(&s.url, &me.c)];
    open(&mut d);
    assert_eq!(d[0].all("New secret…").len(), 2);
    let row = d[0].all("robot")[0];
    let button = d[0].all("New secret…").into_iter().find(|b| b.y > row.y).unwrap();
    d[0].press(button);
    d[0].click("Make a new secret");
    rest(&mut d, 1.5);
    assert_eq!(d[0].all("Your new token. Copy it now: it will not be shown again.").len(), 1);
    // (a token is 26 letters and digits, and it stands alone)
    let secret = d[0].texts().into_iter().find(|t| t.len() == 26 && t.bytes().all(|b| b.is_ascii_alphanumeric())).expect("the new secret");
    let new = Client::from_token(&s.url, &secret).unwrap();
    assert!(refused(old.me(), "401") && new.me().unwrap().id == me.id && other.me().is_ok(), "only the one token changes");
    assert_eq!(listed(), before, "the token's name, state or expiry changed");
    d[0].click("I have saved it");
    assert!(!d[0].texts().contains(&secret));

    // signed in with that token
    let mut by_token = [Device::start(Config::default())];
    by_token[0].log_in(&s.url, "", &secret);
    open(&mut by_token);
    let texts = by_token[0].texts();
    assert!(texts.iter().any(|t| t == "robot") && !texts.iter().any(|t| t == "New secret…"));
    assert!(texts.iter().any(|t| t.starts_with("This app is signed in with a token, so it cannot give one a new secret.")));
}

/// The settings that the web app keeps in the account too: changed in one app, taken over by the other one and by the next sign-in.
#[test]
#[ignore = "needs the local test server"]
fn display_settings_of_the_account_reach_the_other_device() {
    use crate::settings::{Clock, Density, SendMode};
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c)];
    rest(&mut d, 0.5);
    let old = d[0].app.settings.clone();
    let new = Settings { clock: Clock::H24, density: Density::Compact, send_mode: SendMode::CtrlEnter, hide_link_previews: !old.hide_link_previews, skin_tone: 3, ..old.clone() };
    let items = crate::serverprefs::diff(&old, &new);
    assert_eq!(items.len(), 5);
    d[0].app.settings = new.clone();
    d[0].app.write_prefs(items);
    let same = |a: &Settings| (a.clock, a.density, a.send_mode, a.hide_link_previews, a.skin_tone) == (new.clock, new.density, new.send_mode, new.hide_link_previews, new.skin_tone);
    until(&mut d, "the settings on both devices", |d| d.iter().all(|d| same(&d.app.settings)));
    assert!(d[0].app.status.is_empty(), "{}", d[0].app.status);
    let there = me.c.preferences().unwrap();
    let value = |name: &str| there.iter().find(|p| p["name"] == name).map(|p| p["value"].clone()).unwrap_or_default();
    assert_eq!([value("military_time"), value("message_display"), value("send_on_ctrl_enter"), value("emoji_skintone")], ["true", "compact", "true", "1F3FD"]);
    let mut later = [Device::new(&s.url, &me.c)];
    until(&mut later, "the settings after a sign-in", |d| same(&d[0].app.settings));
}
