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

/// The one value of `key` in the query (`None` when it is missing or given twice).
fn one(u: &Url, key: &str) -> Option<String> {
    let mut all = u.query_pairs().filter(|(k, _)| k == key);
    let v = all.next()?.1.into_owned();
    all.next().is_none().then_some(v)
}

/// The server's subpath, from the start page's address (`src/sso.rs` builds it as subpath + the service's page).
fn server_path(start: &Url) -> &str {
    let p = start.path();
    p.strip_suffix("/login/sso/saml").or_else(|| p.rfind("/oauth/").map(|i| &p[..i])).unwrap_or("")
}

/// Is `u` (an http or https address) the server's answer to this very sign-in? Anything else, such as a frame of another site naming
/// the same path, must not end the window.
fn answers(u: &Url, start: &Url) -> bool {
    u.origin() == start.origin()
        && u.username().is_empty()
        && u.password().is_none()
        && u.path() == format!("{}/login/desktop", server_path(start))
        && one(start, "desktop_token").is_some_and(|t| one(u, "client_token") == Some(t))
        && one(u, "server_token").is_some()
}

/// `start` is the page the app asked for, on the server itself.
pub fn nav(address: &str, start: &Url) -> Nav {
    if address == "about:blank" || address == "about:srcdoc" {
        return Nav::Load; // empty frames of identity providers
    }
    let Ok(u) = Url::parse(address) else { return Nav::Refuse };
    let after_scheme = &u.as_str()[u.scheme().len()..];
    match u.scheme() {
        "mattermost" => match Url::parse(&format!("{}{after_scheme}", start.scheme())) {
            Ok(web) if answers(&web, start) => Nav::Answer(u.into()),
            _ => Nav::Refuse,
        },
        // the server's redirect to its own answer page: taken here, so the web app (and its landing page) never loads
        "https" | "http" if answers(&u, start) => Nav::Answer(format!("mattermost{after_scheme}")),
        "https" => Nav::Load,
        "http" if u.origin() == start.origin() => Nav::Load, // the server itself over http (the app allows that for localhost only)
        _ => Nav::Refuse,
    }
}

/// Most characters of a host shown in the title.
const HOST_MAX: usize = 40;

/// The window title: the host of the page being shown, so a look-alike sign-in page can be told apart. A long host loses its start,
/// never its end: the end says whose it is, and the window would otherwise cut exactly that.
pub fn title(address: &str) -> String {
    let Ok(u) = Url::parse(address) else { return "Sign in".into() };
    let host: Vec<char> = u.host_str().unwrap_or("?").chars().collect();
    let cut = host.len().saturating_sub(HOST_MAX);
    let host = format!("{}{}", if cut > 0 { "…" } else { "" }, host[cut..].iter().collect::<String>());
    format!("Sign in at {host}{}", if u.scheme() == "https" { "" } else { " (NOT SECURE)" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_sign_ins_answer_is_taken_and_only_web_pages_load() {
        let s = Url::parse("https://chat.example.com/mm/oauth/gitlab/login?desktop_token=t").unwrap();
        let link = "mattermost://chat.example.com/mm/login/desktop?client_token=t&server_token=c"; // # secret-ok
        assert_eq!(nav(link, &s), Nav::Answer(link.into()));
        assert_eq!(nav(&link.replace("mattermost", "https"), &s), Nav::Answer(link.into()));
        let saml = Url::parse("https://chat.example.com/mm/login/sso/saml?desktop_token=t").unwrap();
        assert_eq!(nav(link, &saml), Nav::Answer(link.into()));
        // another sign-in's, another server's or another path's answer does not end the window
        for other in [
            link.replace("client_token=t", "client_token=x"),
            link.replace("client_token=t&", ""),
            link.replace("chat.example.com", "evil.example"),
            link.replace("chat.example.com", "u@chat.example.com"),
            link.replace("/mm/", "/"),
        ] {
            assert_eq!(nav(&other, &s), Nav::Refuse, "{other}");
            let web = other.replace("mattermost", "https");
            assert!(!matches!(nav(&web, &s), Nav::Answer(_)), "{web}");
        }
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
        let long = title(&format!("https://login.example.com.{}.evil.example/", "a".repeat(60)));
        assert!(long.starts_with("Sign in at …") && long.ends_with(".evil.example"), "{long}");
    }
}
