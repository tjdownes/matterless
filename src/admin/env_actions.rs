// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The actions of the Environment (and two other) settings pages (spec 060, FR-040; bead mtl-b37.12): connection tests, caches, reload,
//! database connections, e-mail invites and the public link salt. Each is asked in a confirmation and sent once, never retried.
//! Endpoints, bodies and permissions were read in the server source (`channels/api4/system.go`, `config.go`, `team.go`, `user.go`); the salt has no
//! endpoint of its own, the web console also just writes a new one with `PUT /config/patch`.
//! A test sends the whole settings section as the server gave it, with what was typed laid over it. A secret nobody typed is still the
//! server's mask there: the server puts its saved one back (`config.Desanitize` for file storage; `TestEmail` only when server, port, user
//! name and certificate check are the saved ones, else it asks for the password again). Nothing of this is saved.
use super::config::{self, Ans, Change, Loaded, Req};
use super::confirm::Confirm;
use super::list::uncertain;
use crate::api::Client;
use crate::post_view::clean_to;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    TestSiteUrl,
    ReloadConfig,
    PurgeCaches,
    RecycleDb,
    TestFiles,
    TestEmail,
    InvalidateInvites,
    NewSalt,
}

/// A confirmed action: for the tests also what was typed on the page (and for the site URL, the address shown in the question).
pub struct Run {
    pub action: Action,
    changes: Vec<Change>,
    url: String,
}

impl Action {
    pub fn on_page(page: &str) -> &'static [Action] {
        match page {
            "web_server" => &[Action::TestSiteUrl, Action::ReloadConfig, Action::PurgeCaches],
            "database" => &[Action::RecycleDb],
            "file_storage" => &[Action::TestFiles],
            "smtp" => &[Action::TestEmail],
            "signup" => &[Action::InvalidateInvites],
            "public_links" => &[Action::NewSalt],
            _ => &[],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::TestSiteUrl => "Test live URL...",
            Action::ReloadConfig => "Reload configuration from disk...",
            Action::PurgeCaches => "Purge all caches...",
            Action::RecycleDb => "Recycle database connections...",
            Action::TestFiles => "Test connection...",
            Action::TestEmail => "Send test email...",
            Action::InvalidateInvites => "Invalidate pending email invites...",
            Action::NewSalt => "Regenerate public link salt...",
        }
    }

    /// The answer may hold other settings than the ones shown.
    pub fn changes_config(self) -> bool {
        matches!(self, Action::ReloadConfig | Action::NewSalt)
    }

    pub fn done(self) -> &'static str {
        match self {
            Action::TestSiteUrl => "Test successful: the server reached that address.",
            Action::ReloadConfig => "The server reloaded its configuration from disk.",
            Action::PurgeCaches => "All caches were purged.",
            Action::RecycleDb => "The server is recycling its database connections.",
            Action::TestFiles => "Test successful: the server reached the file storage.",
            Action::TestEmail => "The server sent a test email to your address. Check that it arrives.",
            Action::InvalidateInvites => "All pending email invites were invalidated.",
            Action::NewSalt => "The server accepted the request for a new public link salt. It never shows the salt, so check that an old public link no longer opens.",
        }
    }
}

/// How many personal access tokens break the saved maximum lifetime (0 when none is set). Needs `manage_system`.
pub fn count_tokens(c: &Client) -> Result<u64, String> {
    let v = c.get_value("/users/tokens/non_compliant/count").map_err(|e| {
        let e = e.to_string();
        if crate::api::status(&e) == Some(404) { "This server cannot do this: it needs Mattermost 12.0 or newer.".into() } else { e }
    })?;
    v["count"].as_u64().ok_or_else(|| "The server did not say how many tokens there are.".into())
}

/// The question before revoking the `tokens` just counted.
pub fn ask_revoke(server: &str, tokens: u64) -> (Confirm, Req) {
    let object = format!("{tokens} personal access token{}", if tokens == 1 { "" } else { "s" });
    let c = Confirm::new(server, "Revoke", &object, "Every token of a person or their bot that never expires, or expires later than the saved maximum lifetime allows, is deleted with its sessions. This cannot be undone.")
        .risk("Whatever uses such a token stops working, this app included if you signed in with one.")
        .button("Revoke tokens")
        .typed("REVOKE");
    (c, Req::RevokeTokens(tokens))
}

/// Revokes them, unless there are more by now than the `shown` ones. The server's own count of what it revoked (none: it did not say).
/// shortcut: tokens made between this count and the revocation go too (the server takes no expected number).
pub fn revoke_tokens(c: &Client, shown: u64) -> Result<Option<u64>, String> {
    if count_tokens(c)? > shown {
        return Err("More tokens would be revoked now than you were shown. Nothing was changed: try again.".into());
    }
    let v = c.raw("POST", "/users/tokens/non_compliant/revoke", None).map_err(|e| uncertain(clean_to(&e.to_string(), 500)))?;
    Ok(v["count"].as_u64())
}

/// The question before `action`, and the request it confirms. `Err`: why it cannot be asked.
pub fn ask(server: &str, action: Action, loaded: &Loaded, changes: Vec<Change>) -> Result<(Confirm, Req), String> {
    let shown = |path: &str| {
        let typed = changes.iter().find(|c| c.field.path == path).map(|c| c.to.0.clone());
        let saved = || config::PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).and_then(|f| loaded.text(f));
        typed.or_else(saved).unwrap_or_default().trim().to_string()
    };
    let (mut url, mut details) = (String::new(), Vec::new());
    let c = |verb: &str, object: &str, effect: &str| Confirm::new(server, verb, object, effect);
    let question = match action {
        Action::TestSiteUrl => {
            url = shown("ServiceSettings.SiteURL").trim_end_matches('/').to_string();
            if url.is_empty() || url.contains(config::HIDDEN) {
                return Err("Type the site URL to test (with its user name and password, if it has one).".into());
            }
            // a typed user name and password are sent, but not put on screen
            details.push(format!("Address: {}", clean_to(&config::hide_login(&url).unwrap_or_else(|| url.clone()), 300)));
            c("Test", "the site URL", "The server sends a request to this address. Nothing is saved.").button("Run test")
        }
        Action::TestFiles => {
            details.extend(["FileSettings.DriverName", "FileSettings.AmazonS3Endpoint", "FileSettings.AmazonS3Bucket"].map(|p| format!("{p}: {}", clean_to(&shown(p), 200))));
            c("Test", "the file storage connection", "The server connects to this storage with the values on this page; an empty secret means the saved one. Nothing is saved.").button("Run test")
        }
        Action::TestEmail => {
            details.extend(["EmailSettings.SMTPServer", "EmailSettings.SMTPPort", "EmailSettings.SMTPUsername"].map(|p| format!("{p}: {}", clean_to(&shown(p), 200))));
            c("Send", "a test email", "The server emails your address using the values on this page (its saved ones if you are not a system administrator). Nothing is saved. Some servers, 12.2.1 among them, always test their saved settings instead: save first to be sure.").button("Send test email")
        }
        Action::ReloadConfig => c("Reload", "the configuration", "The server reads its configuration from disk again; it applies to everyone at once.").risk("If the file on disk is wrong or old, settings change for everyone."),
        Action::PurgeCaches => c("Purge", "all caches", "The server drops its in-memory caches (sessions, users, channels and more) on every node.").risk("The server can be slow for everyone until the caches fill again."),
        Action::RecycleDb => c("Recycle", "database connections", "The server closes its database connections over the next seconds and opens new ones.").risk("Requests can be slow or fail while this happens."),
        Action::InvalidateInvites => c("Invalidate", "all pending email invites", "Every invitation link sent by email and not yet used stops working, for members and guests. This cannot be undone.").typed("INVALIDATE"),
        Action::NewSalt => c("Regenerate", "the public link salt", "The server's public file link salt is replaced with a new random one. This cannot be undone.").risk("Every public file link made before stops working.").typed("REGENERATE"),
    };
    if matches!(action, Action::TestFiles | Action::TestEmail) {
        details.extend(changes.iter().map(config::diff_line));
    }
    Ok((question.details(details), Req::Run(Run { action, changes, url })))
}

/// The request of an action that needs nothing read first.
fn call(action: Action, url: &str) -> Option<(&'static str, &'static str, Option<Value>)> {
    Some(match action {
        Action::TestSiteUrl => ("POST", "/site_url/test", Some(json!({"site_url": url}))),
        Action::ReloadConfig => ("POST", "/config/reload", None),
        Action::PurgeCaches => ("POST", "/caches/invalidate", None),
        Action::RecycleDb => ("POST", "/database/recycle", None),
        Action::InvalidateInvites => ("DELETE", "/teams/invites/email", None),
        Action::TestFiles | Action::TestEmail | Action::NewSalt => return None,
    })
}

/// The body of a connection test: `section` of the configuration as just read, with what was typed for it. `None`: not readable.
fn test_body(cfg: &Value, section: &str, changes: &[Change]) -> Option<Value> {
    let mut s = cfg.get(section)?.as_object()?.clone();
    for c in changes {
        if let Some((_, key)) = c.field.path.split_once('.').filter(|p| p.0 == section)
            && let Some(v) = config::value(&c.field.input, &c.to.0)
        {
            s.insert(key.into(), v);
        }
    }
    Some(json!({ section: s }))
}

/// Why the salt cannot be replaced. A restricted server answers 200 to the patch and drops the salt from it.
fn salt_refusal(now: &Loaded) -> Option<&'static str> {
    if now.cfg()["ExperimentalSettings"]["RestrictSystemAdmin"].as_bool() == Some(true) {
        return Some("This server restricts what administrators may change, so it would keep the old salt. Nothing was changed.");
    }
    now.locked("FileSettings.PublicLinkSalt").then_some("The public link salt is set by an environment variable. Nothing was changed.")
}

/// 32 characters (the server's least) of 32 symbols, from the system's random numbers: 160 bits.
fn salt() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("No random numbers from the system: {e}"))?;
    Ok(b.iter().map(|x| char::from(b"abcdefghijklmnopqrstuvwxyz234567"[usize::from(x % 32)])).collect())
}

fn salt_patch(fresh: &Value, salt: &str) -> Value {
    let mut body = config::patch(fresh, &[]);
    body["FileSettings"]["PublicLinkSalt"] = json!(salt);
    body
}

/// Runs on a worker thread.
pub fn run(c: &Client, r: Run) -> Result<Ans, String> {
    let send = |method: &str, path: &str, body: Option<Value>| c.raw(method, path, body).map(drop).map_err(|e| clean_to(&e.to_string(), 500));
    if let Some((method, path, body)) = call(r.action, &r.url) {
        // a failed test changed nothing; anything else may have happened although the answer was lost
        send(method, path, body).map_err(|e| if r.action == Action::TestSiteUrl { e } else { uncertain(e) })?;
    } else if r.action == Action::NewSalt {
        let (cfg, env) = config::read(c)?;
        let now = Loaded::new(cfg, env);
        if let Some(why) = salt_refusal(&now) {
            return Err(why.into());
        }
        // `now` is scrubbed, but a patch takes nothing from it except the plain strings it must send back
        send("PUT", "/config/patch", Some(salt_patch(now.cfg(), &salt()?))).map_err(uncertain)?;
    } else {
        let (path, section) = if r.action == Action::TestEmail { ("/email/test", "EmailSettings") } else { ("/file/s3_test", "FileSettings") };
        // read unscrubbed: what comes back to the server must be what it sent
        let cfg = c.get_value("/config").map_err(|e| e.to_string())?;
        let body = test_body(&cfg, section, &r.changes).ok_or("The server's settings for this test could not be read.")?;
        send("POST", path, Some(body))?;
    }
    let reread = r.action.changes_config().then(|| config::read(c).ok()).flatten();
    Ok(Ans::Ran(r.action, reread.map(|(cfg, env)| Box::new(Loaded::new(cfg, env)))))
}

#[cfg(test)]
mod tests {
    use super::super::config::{PAGES, changes, demo};
    use super::super::actions::Secret;
    use super::*;

    fn typed(page: &str, pairs: &[(&'static str, &str)]) -> Vec<Change> {
        let fields = PAGES.iter().find(|p| p.0 == page).unwrap().1;
        let edits = pairs.iter().map(|(k, v)| (*k, Secret(v.to_string()))).collect();
        changes(&demo(), fields, &edits).unwrap()
    }

    #[test]
    fn a_test_sends_the_saved_section_with_the_typed_values_and_keeps_the_mask() {
        let mask = "*".repeat(32);
        let cfg = json!({"EmailSettings": {"SMTPPort": "25", "SMTPPassword": mask, "SMTPServerTimeout": 10}, "SqlSettings": {"DataSource": "x"}});
        let c = typed("smtp", &[("EmailSettings.SMTPPort", "2525")]);
        assert_eq!(test_body(&cfg, "EmailSettings", &c), Some(json!({"EmailSettings": {"SMTPPort": "2525", "SMTPPassword": mask, "SMTPServerTimeout": 10}})));
        let c = typed("smtp", &[("EmailSettings.SMTPPassword", "hunter2")]);
        assert_eq!(test_body(&cfg, "EmailSettings", &c).unwrap()["EmailSettings"]["SMTPPassword"], "hunter2");
        assert_eq!(test_body(&cfg, "FileSettings", &c), None);
    }

    #[test]
    fn a_new_salt_is_long_random_and_the_only_setting_written() {
        let (a, b) = (salt().unwrap(), salt().unwrap());
        assert!(a.len() == 32 && a != b && a.bytes().all(|c| c.is_ascii_alphanumeric()));
        let p = salt_patch(&json!({"RateLimitSettings": {"VaryByHeader": "X"}, "FileSettings": {"Directory": "d"}}), &a);
        assert_eq!(p, json!({"RateLimitSettings": {"VaryByHeader": "X"}, "FileSettings": {"PublicLinkSalt": a}}));
    }

    #[test]
    fn the_salt_is_not_patched_where_the_server_would_drop_it() {
        let cfg = |on: bool| json!({"ExperimentalSettings": {"RestrictSystemAdmin": on}});
        assert!(salt_refusal(&Loaded::new(cfg(true), Value::Null)).is_some());
        assert!(salt_refusal(&Loaded::new(cfg(false), Value::Null)).is_none());
        assert!(salt_refusal(&Loaded::new(cfg(false), json!({"FileSettings": {"PublicLinkSalt": true}}))).is_some());
    }

    #[test]
    fn each_action_has_its_request_and_its_question() {
        assert_eq!(call(Action::TestSiteUrl, "https://a"), Some(("POST", "/site_url/test", Some(json!({"site_url": "https://a"})))));
        assert_eq!(call(Action::InvalidateInvites, ""), Some(("DELETE", "/teams/invites/email", None)));
        for page in PAGES.iter().map(|p| p.0) {
            for &a in Action::on_page(page) {
                let (q, _) = ask("chat", a, &demo(), Vec::new()).unwrap();
                assert_eq!(q.ready(), !matches!(a, Action::InvalidateInvites | Action::NewSalt), "{a:?} typed word");
            }
        }
        assert_eq!(["web_server", "database", "file_storage", "smtp", "signup", "public_links"].iter().map(|p| Action::on_page(p).len()).sum::<usize>(), 8);
        let c = typed("smtp", &[("EmailSettings.SMTPPassword", "hunter2")]);
        let (q, _) = ask("chat", Action::TestEmail, &demo(), c).unwrap();
        assert!(q.details.iter().all(|d| !d.contains("hunter2")), "{:?}", q.details);
    }

    #[test]
    fn revoking_tokens_names_the_count_and_asks_for_a_word() {
        let (q, req) = ask_revoke("chat", 3);
        assert_eq!((q.title().as_str(), q.prompt().as_deref()), ("Revoke 3 personal access tokens?", Some("Type REVOKE to confirm")));
        assert!(matches!(req, Req::RevokeTokens(3)));
    }

    #[test]
    fn tokens_are_revoked_only_if_there_are_no_more_than_shown() {
        use super::super::crud::serve;
        let (c, asked) = serve(vec![(200, r#"{"count":4}"#)]);
        assert!(revoke_tokens(&c, 3).is_err_and(|e| e.contains("Nothing was changed")));
        assert_eq!(*asked.lock().unwrap(), ["GET /users/tokens/non_compliant/count"]);
        let (c, asked) = serve(vec![(200, r#"{"count":3}"#), (200, r#"{"count":2}"#)]);
        assert_eq!(revoke_tokens(&c, 3), Ok(Some(2)), "what the server says it did");
        assert_eq!(asked.lock().unwrap()[1], "POST /users/tokens/non_compliant/revoke {}");
        let (c, _) = serve(vec![(200, r#"{"count":3}"#), (500, r#"{"message":"batch limit"}"#)]);
        assert!(revoke_tokens(&c, 3).is_err_and(|e| e.contains("may have been made") && e.contains("batch limit")));
        let (c, _) = serve(vec![(404, "{}")]);
        assert!(count_tokens(&c).is_err_and(|e| e.contains("12.0")));
    }

    #[test]
    fn the_site_url_asked_about_is_the_one_sent() {
        let c = typed("web_server", &[("ServiceSettings.SiteURL", " https://new.example/ ")]);
        let (q, req) = ask("chat", Action::TestSiteUrl, &demo(), c).unwrap();
        assert!(q.details.iter().any(|d| d == "Address: https://new.example"), "{:?}", q.details);
        assert!(matches!(req, Req::Run(r) if r.url == "https://new.example"));
        let c = typed("web_server", &[("ServiceSettings.SiteURL", "https://u:hunter2@new.example")]);
        let (q, req) = ask("chat", Action::TestSiteUrl, &demo(), c).unwrap();
        assert!(q.details.iter().any(|d| d == "Address: https://***@new.example") && q.details.iter().all(|d| !d.contains("hunter2")), "{:?}", q.details);
        assert!(matches!(req, Req::Run(r) if r.url == "https://u:hunter2@new.example"));
        let hidden = Loaded::new(json!({"ServiceSettings": {"SiteURL": "https://u:p@h"}}), Value::Null);
        assert!(ask("chat", Action::TestSiteUrl, &hidden, Vec::new()).is_err());
    }
}
