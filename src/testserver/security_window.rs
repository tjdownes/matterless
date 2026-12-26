// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Security window of the whole app: where I am signed in, and signing another place or this app out there.

use super::device::{Device, rest, within};
use super::*;

const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

/// Signed in as a browser.
fn browser(s: &Server, name: &str, password: &str) -> Client {
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).user_agent(FIREFOX).timeout_global(Some(Duration::from_secs(30))).build().into();
    let r = agent.post(&format!("{}/api/v4/users/login", s.url)).send_json(json!({"login_id": name, "password": password})).expect("the browser's sign-in");
    Client::from_token(&s.url, r.headers()["token"].to_str().unwrap()).unwrap()
}

/// Presses "Sign out…" of this place in the list and confirms it.
fn sign_out(d: &mut Device, place: &str) {
    let row = d.all(place)[0];
    let button = d.all("Sign out…").into_iter().filter(|b| b.y > row.y).min_by(|a, b| a.y.total_cmp(&b.y)).expect("its button");
    d.press(button);
    d.click("Sign out");
}

#[test]
#[ignore = "needs the local test server"]
fn another_place_is_signed_out_and_then_this_app() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let web = browser(&s, &me.name, &me.password);
    let mut all = [Device::new(&s.url, &me.c), Device::new(&s.url, &web)];
    all[0].app.open_security();
    rest(&mut all, 0.5);
    all[0].click("Sessions");
    let listed = |d: &mut Device, want: (usize, usize)| {
        let start = Instant::now();
        while (d.all("Firefox/140.0 on Linux").len(), d.all("Sign out…").len()) != want {
            assert!(start.elapsed().as_secs() < 30, "the list has not (this browser, places) {want:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    listed(&mut all[0], (1, 2));
    assert_eq!(all[0].all("Places signed in to your account. The server does not say which one is this app.").len(), 1);

    sign_out(&mut all[0], "Firefox/140.0 on Linux");
    listed(&mut all[0], (0, 1));
    assert!(refused(web.me(), "401") && me.c.me().is_ok());
    // the one left is this app: the server has no better name for it (bead mtl-w0ka)
    sign_out(&mut all[0], crate::security::UNKNOWN_LABEL);
    // (told by nobody: each app finds out from a refusal, and asks twice, 30 s apart, before it believes it)
    all[1].app.cmd(Cmd::Statuses(vec![me.id.clone()]));
    within(100, &mut all, "end of both sessions", |d| d.iter().all(|d| !d.app.logged_in));
    assert!(refused(me.c.me(), "401"));
    for d in &all {
        assert_eq!(d.app.status, "The server ended your session. Please log in again.");
        assert!(d.app.channels.is_empty() && d.app.posts.is_empty() && !d.app.security_modal());
    }
}
