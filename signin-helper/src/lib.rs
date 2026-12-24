// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the sign-in window does with each address: the part without GTK, so it is tested on every platform.

use url::Url;

#[derive(Debug, PartialEq)]
pub enum Nav {
    Load,
    /// The server's answer, as the `mattermost://` link the app checks (`src/sso.rs`): it is never loaded or given to the system.
    Answer(String),
    Refuse,
}

/// `start` is the page the app asked for, on the server itself.
pub fn nav(address: &str, start: &Url) -> Nav {
    if address == "about:blank" || address == "about:srcdoc" {
        return Nav::Load; // empty frames of identity providers
    }
    let Ok(u) = Url::parse(address) else { return Nav::Refuse };
    let own = u.origin() == start.origin();
    let answer_path = u.path().ends_with("/login/desktop");
    match u.scheme() {
        "mattermost" if answer_path => Nav::Answer(address.to_string()),
        // the server's redirect to its own answer page: taken here, so the web app (and its landing page) never loads
        "https" | "http" if own && answer_path && u.query_pairs().any(|(k, _)| k == "server_token") => {
            Nav::Answer(format!("mattermost{}", &u.as_str()[u.scheme().len()..]))
        }
        "https" => Nav::Load,
        "http" if own => Nav::Load, // the server itself over http (the app allows that for localhost only)
        _ => Nav::Refuse,
    }
}

/// The window title: the host of the page being shown, so a look-alike sign-in page can be told apart.
pub fn title(address: &str) -> String {
    match Url::parse(address) {
        Ok(u) if u.scheme() == "https" => format!("Sign in at {}", u.host_str().unwrap_or("?")),
        Ok(u) => format!("Sign in at {} (NOT SECURE)", u.host_str().unwrap_or("?")),
        Err(_) => "Sign in".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_taken_and_only_web_pages_load() {
        let s = Url::parse("https://chat.example.com/mm/oauth/gitlab/login?desktop_token=t").unwrap();
        let link = "mattermost://chat.example.com/mm/login/desktop?client_token=t&server_token=c"; // # secret-ok
        assert_eq!(nav(link, &s), Nav::Answer(link.into()));
        assert_eq!(nav(&link.replace("mattermost", "https"), &s), Nav::Answer(link.into()));
        // another site's page of that name is just a page
        assert_eq!(nav("https://idp.example/login/desktop?server_token=c", &s), Nav::Load);
        assert_eq!(nav("https://idp.example/auth", &s), Nav::Load);
        assert_eq!(nav("about:blank", &s), Nav::Load);
        for bad in ["http://chat.example.com/x", "http://idp.example/", "file:///etc/passwd", "data:text/html,x", "mattermost://h/team/pl/x", "ssh://h", "junk"] {
            assert_eq!(nav(bad, &s), Nav::Refuse, "{bad}");
        }
        let local = Url::parse("http://localhost:8065/oauth/gitlab/login").unwrap();
        assert_eq!(nav("http://localhost:8065/x", &local), Nav::Load);
        assert_eq!(nav("http://localhost:9999/x", &local), Nav::Refuse);
    }

    #[test]
    fn the_title_names_the_host() {
        assert_eq!(title("https://idp.example/a?b"), "Sign in at idp.example");
        assert!(title("https://аpple.com/").contains("xn--")); // a look-alike letter shows as punycode
        assert!(title("http://localhost:1/").ends_with("(NOT SECURE)"));
    }
}
