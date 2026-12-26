// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console of the whole app: what gives power away or destroys something asks for a typed word, and Enter in its box sends nothing.

use super::device::{Device, rest, until};
use super::*;
use crate::{settings::Settings, store::Config};
use eframe::egui;

/// Where the console's menu and its page are.
const MENU: f32 = 150.0;
const PAGE: f32 = 760.0;

/// The console, open on the page with this name in its menu.
fn console(s: &Server, page: &str) -> [Device; 1] {
    let mut d = [Device::with(&s.url, &s.login("admin"), Config { settings: Settings { show_admin_preview: true, ..Default::default() }, ..Default::default() })];
    until(&mut d, "right to the console", |d| d[0].app.admin_entry());
    d[0].app.open_admin();
    d[0].press_below(MENU, &format!("    {page}"));
    d
}

/// Presses `action`, then its question's button (`yes`), which waits for the typed word.
fn confirm(d: &mut [Device; 1], action: &str, yes: &str, word: &str, sent: impl Fn() -> bool) {
    d[0].press_below(PAGE, action);
    d[0].click(yes);
    rest(d, 0.3);
    d[0].frame(vec![egui::Event::Text(word.into())]);
    d[0].frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    rest(d, 1.0);
    assert_eq!(d[0].all(word).len(), 1, "the word is in the box");
    assert!(!sent() && d[0].all(yes).len() == 1, "{yes} was sent before its button was pressed with the word in the box");
    d[0].click(yes);
    until(d, yes, |_| sent());
}

#[test]
#[ignore = "needs the local test server"]
fn giving_someone_power_asks_for_their_name() {
    let Some(s) = Server::get() else { return };
    let (admin, who) = (s.login("admin"), person(&s));
    let team = admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let mut d = console(&s, "Users");
    d[0].press_below(PAGE, "Search name, username or email");
    d[0].frame(vec![egui::Event::Text(who.name.clone())]);
    d[0].click("Search"); // (the first page alone may not have them)
    d[0].press_below(PAGE, &format!("{}@example.com", who.name));

    let team_admin = || admin.get_value(&format!("/teams/{team}/members/{}", who.id)).unwrap()["scheme_admin"] == true;
    confirm(&mut d, "Make team admin…", "Make team admin", &who.name, team_admin);
    d[0].press_below(PAGE, "Test (team admin)"); // the app has its answer too: before it no role can be chosen
    // (the one delegated role that a server without a licence accepts)
    d[0].press_below(PAGE, "Choose a role");
    d[0].press_below(PAGE, "Custom group manager");
    let holds = || admin.get_value(&format!("/users/{}", who.id)).unwrap()["roles"].as_str().is_some_and(|r| r.contains("system_custom_group_admin"));
    confirm(&mut d, "Give role…", "Give role", &who.name, holds);
}

#[test]
#[ignore = "needs the local test server"]
fn removing_the_brand_image_asks_for_a_word() {
    let Some(s) = Server::get() else { return };
    let admin = s.login("admin");
    let _one = global();
    let before = admin.brand_image().unwrap();
    let _undo = Undo("the brand image", || {
        let r = match &before {
            Some(old) => admin.set_brand_image(old),
            None if matches!(admin.brand_image(), Ok(None)) => Ok(()),
            None => admin.raw("DELETE", "/brand/image", None).map(drop),
        };
        r.map_err(|e| e.to_string())
    });
    admin.set_brand_image(&png()).unwrap();
    let mut d = console(&s, "Customization");
    confirm(&mut d, "Remove brand image...", "Remove", "REMOVE", || admin.brand_image().unwrap().is_none());
}
