// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Single sign-on (spec 005, bead mtl-sgy), the way the official desktop app does it. The sign-in page is opened with a random
//! `desktop_token`; after the identity provider the server sends it to `/login/desktop?client_token=<ours>&server_token=<one-time code>`.
//! The code is traded for a session at `/api/v4/users/login/desktop_token` (`Client::login_desktop`, the server consumes it and it lasts
//! 3 minutes). Where that page is opened differs:
//! - macOS and Windows: the system browser. The server's page opens the same address as a `mattermost://` link, which reaches this app
//!   like any other (`extlink`, `instance`).
//! - Linux (`IN_APP`): our own window (`signin-helper`, `signin_window`), which hands the answer back over a pipe, so the code is never on
//!   a command line that other users can read. Sign-in links from outside are ignored there, and there is no fallback to the browser.
//!
//! An answer counts only while an attempt is waiting, for the same server, carrying that attempt's `client_token`, once. The limits of
//! the browser way come from the server's design and are not closed here:
//! - The code is not bound to the token. Whoever gets the link can sign in as the user: another program registered for `mattermost://`
//!   (the official app has the same exposure), on Windows also a program that reads the command line that passes the link to the app.
//! - `client_token` is in the address the browser opens (history, extensions, server logs). Whoever learns it while the attempt waits and
//!   gets a link opened on this computer can sign the app in to *their* account (login CSRF).

use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use url::Url;

#[path = "../signin-helper/src/answer.rs"]
mod answer;

/// Sign in inside a window of our own instead of the system browser.
pub const IN_APP: bool = cfg!(target_os = "linux");

pub const UNAVAILABLE: &str = "Single sign-on is unavailable: its sign-in window could not run (it needs the matterless-signin program and WebKitGTK 4.1). Use a personal access token.";

/// How long the browser has to come back.
pub const TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub struct Provider {
    /// What the button says.
    pub label: String,
    /// The sign-in page under the server address.
    pub path: &'static str,
}

/// The sign-in services the server says are on (`/config/client`, read before sign-in).
pub fn providers(config: &Value) -> Vec<Provider> {
    let all = [
        ("EnableSignUpWithGitLab", "GitLabButtonText", "GitLab", "/oauth/gitlab/login"),
        ("EnableSignUpWithGoogle", "", "Google", "/oauth/google/login"),
        ("EnableSignUpWithOffice365", "", "Office 365", "/oauth/office365/login"),
        ("EnableSignUpWithOpenId", "OpenIdButtonText", "OpenID", "/oauth/openid/login"),
        ("EnableSaml", "SamlLoginButtonText", "SAML", "/login/sso/saml"),
    ];
    all.iter()
        .filter(|(on, ..)| config[*on].as_str() == Some("true"))
        .map(|&(_, text, name, path)| {
            let label = crate::clean_to(config[text].as_str().unwrap_or(""), 40);
            Provider { label: if label.trim().is_empty() { name.to_string() } else { label }, path }
        })
        .collect()
}

/// One sign-in waiting for the browser.
pub struct Attempt {
    pub server: String,
    /// Our sign-in window, where one is used; it closes with the attempt.
    pub window: Option<crate::signin_window::Window>,
    state: String,
    until: Instant,
    /// The same limit by the wall clock: `Instant` stands still while some systems sleep.
    until_wall: SystemTime,
}

impl Attempt {
    /// A new attempt for `server` (already `normalize`d), with 256 fresh random bits as hex.
    pub fn new(server: &str, now: Instant) -> Result<Self, String> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).map_err(|e| format!("no random numbers from the system: {e}"))?;
        Ok(Self { server: server.to_string(), window: None, state: b.iter().map(|x| format!("{x:02x}")).collect(), until: now + TIMEOUT, until_wall: SystemTime::now() + TIMEOUT })
    }

    /// The page to open in the browser.
    pub fn page(&self, p: &Provider) -> String {
        format!("{}{}?desktop_token={}", self.server, p.path, self.state)
    }

    pub fn expired(&self, now: Instant, wall: SystemTime) -> bool {
        now >= self.until || wall >= self.until_wall
    }

    /// The one-time code in `link`, when the link answers this attempt: the server's own host, port and path, our token exactly once,
    /// a plain code exactly once, in time.
    pub fn accept(&self, link: &str, now: Instant) -> Option<String> {
        let server = Url::parse(&self.server).ok()?;
        let u = Url::parse(&format!("{}://{}", server.scheme(), after_scheme(link)?)).ok()?;
        if self.expired(now, SystemTime::now()) {
            return None;
        }
        answer::code(&u, &server, server.path().trim_end_matches('/'), &self.state).filter(|c| !c.is_empty() && c.len() <= 128 && c.bytes().all(|b| b.is_ascii_alphanumeric()))
    }
}

fn after_scheme(link: &str) -> Option<&str> {
    let (scheme, rest) = link.trim().split_once("://")?;
    scheme.eq_ignore_ascii_case("mattermost").then_some(rest)
}

/// Is this the sign-in answer of some attempt (ours or not)? Such a link carries a credential: it is never queued as a message link.
pub fn is_answer(link: &str) -> bool {
    after_scheme(link).is_some_and(|r| r.split(['?', '#']).next().is_some_and(|p| p.trim_end_matches('/').ends_with("/login/desktop")))
}

/// What the login form shows for single sign-on.
pub enum Step {
    /// Asking the server (the address) what it offers.
    Asking(String),
    Choose(String, Vec<Provider>),
    Waiting(Attempt),
}

#[cfg(test)]
#[allow(clippy::duplicate_mod)] // the window's code as it is, its copy of `answer` included
#[path = "../signin-helper/src/lib.rs"]
mod signin_helper;

#[cfg(test)]
mod tests {
    use super::signin_helper::{Nav, nav};
    use super::*;
    use serde_json::json;

    /// The page the app opens, what the Linux window makes of the server's redirect after it, and what the app then takes.
    #[test]
    fn the_sign_in_window_and_the_app_agree_on_the_answer() {
        let t = Instant::now();
        for server in ["https://chat.example.com", "https://chat.example.com/mm", "https://chat.example.com:8443/a/oauth/b", "http://localhost:8065"] {
            let a = Attempt::new(server, t).unwrap();
            let s = a.state.clone();
            for path in ["/oauth/gitlab/login", "/oauth/google/login", "/oauth/office365/login", "/oauth/openid/login", "/login/sso/saml"] {
                let start = Url::parse(&a.page(&Provider { label: "x".into(), path })).unwrap();
                // (what follows the server's address, the code the app takes, whether the window ends with it)
                let good = format!("/login/desktop?client_token={s}&server_token=abc123");
                for (rest, code, ends) in [
                    (good.clone(), Some("abc123"), true),
                    (format!("/login/desktop?server_token=abc123&client_token={s}&x=1#y"), Some("abc123"), true), // # secret-ok
                    (good.replace("abc123", "a%2Fb"), None, true), // the app alone judges the code
                    (good.replace("abc123", ""), None, true),
                    (good.replace("abc123", &"a".repeat(129)), None, true),
                    (good.replace(&s, "x"), None, false),
                    (good.replace(&s, &format!("{s}0")), None, false),
                    (good.replace(&s, ""), None, false),
                    (format!("{good}&server_token=b"), None, false), // # secret-ok
                    (format!("{good}&client_token={s}"), None, false),
                    (format!("/login/desktop?client_token={s}"), None, false),
                    (format!("/login/desktop?server_token={s}"), None, false),
                    (good.replace("/login/desktop", "/login/desktop/"), None, false),
                    (good.replace("/login/desktop", "/other/login/desktop"), None, false),
                    (good.replace("/login/desktop", "/login"), None, false),
                ] {
                    let web = format!("{server}{rest}");
                    let link = web.replacen(start.scheme(), "mattermost", 1);
                    for address in [&web, &link] {
                        let shown = address.replace(&s, "<state>");
                        match nav(address, &start) {
                            Nav::Answer(l) => assert!(ends && a.accept(&l, t).as_deref() == code, "{shown}"),
                            _ => assert!(!ends, "{shown}"),
                        }
                    }
                    assert_eq!(a.accept(&link, t).as_deref(), code, "{}", link.replace(&s, "<state>"));
                }
                // another server, port, scheme or user
                for other in ["https://evil.example", "https://chat.example.com.evil.example", "https://u@chat.example.com", "https://:p@chat.example.com", "https://chat.example.com:1", "http://chat.example.com"] {
                    let web = format!("{other}{}{good}", Url::parse(server).unwrap().path().trim_end_matches('/'));
                    assert!(!matches!(nav(&web, &start), Nav::Answer(_)), "{other}");
                    if other != "http://chat.example.com" { // (a `mattermost://` link says no scheme)
                        let link = web.replacen("https", "mattermost", 1);
                        assert!(!matches!(nav(&link, &start), Nav::Answer(_)) && a.accept(&link, t).is_none(), "{other}");
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_services_that_are_on_are_offered() {
        let v = json!({"EnableSignUpWithGitLab": "true", "EnableSaml": "true", "SamlLoginButtonText": "Acme\nlogin", "EnableSignUpWithGoogle": "false"});
        let p = providers(&v);
        assert_eq!(p.iter().map(|p| p.path).collect::<Vec<_>>(), ["/oauth/gitlab/login", "/login/sso/saml"]);
        assert_eq!(p[0].label, "GitLab");
        assert!(!p[1].label.contains('\n'));
        assert!(providers(&Value::Null).is_empty());
    }

    #[test]
    fn only_the_answer_to_this_attempt_is_accepted() {
        let t = Instant::now();
        let a = Attempt::new("https://chat.example.com/mm", t).unwrap();
        let s = a.state.clone();
        assert_eq!(s.len(), 64);
        assert_ne!(s, Attempt::new("https://chat.example.com", t).unwrap().state);
        assert!(a.page(&Provider { label: "G".into(), path: "/oauth/gitlab/login" }).starts_with("https://chat.example.com/mm/oauth/gitlab/login?desktop_token="));
        let base = "mattermost://chat.example.com/mm/login/desktop";
        let good = format!("{base}?client_token={s}&server_token=abc123");
        assert_eq!(a.accept(&good, t).as_deref(), Some("abc123"));
        assert_eq!(a.accept(&good.replace("mattermost://chat.example.com", "MatterMost://CHAT.example.com:443"), t).as_deref(), Some("abc123"));
        assert_eq!(a.accept(&good, t + TIMEOUT), None);
        let wall = SystemTime::now();
        assert!(!a.expired(t, wall));
        assert!(a.expired(t, wall + TIMEOUT), "asleep: only the wall clock moved");
        for bad in [
            format!("{base}?client_token={}&server_token=abc", "0".repeat(64)),
            format!("{base}?server_token=abc"),
            format!("{base}?client_token={s}"),
            format!("{base}?client_token={s}&server_token="),
            format!("{base}?client_token={s}&server_token=a%2Fb"),
            format!("{base}?client_token={s}&server_token=a&server_token=b"), // # secret-ok
            format!("{base}?client_token={s}&client_token=x&server_token=a"), // # secret-ok
            good.replace("chat.example.com", "evil.example"),
            good.replace("chat.example.com", "chat.example.com.evil.example"),
            good.replace("chat.example.com", "chat.example.com:8443"),
            good.replace("chat.example.com", "u@chat.example.com"),
            good.replace("/mm/", "/"),
            good.replace("mattermost://", "https://"),
        ] {
            assert_eq!(a.accept(&bad, t), None, "{}", bad.replace(&s, "<state>"));
        }
    }

    #[test]
    fn answers_are_told_from_message_links() {
        assert!(is_answer("mattermost://h/login/desktop?client_token=a&server_token=b")); // # secret-ok
        assert!(is_answer(" MATTERMOST://h:1/sub/login/desktop/?x"));
        assert!(!is_answer("mattermost://h/team/pl/abc"));
        assert!(!is_answer("https://h/login/desktop?x"));
        assert!(!is_answer("mattermost://h/team/channels/x?next=/login/desktop"));
    }
}
