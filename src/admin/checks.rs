// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Workspace Optimization page of the Admin console (spec 060, FR-014): the web console's checks that need no licence, computed here
//! from `GET /config`, the server's health answer and its counts (compared with `workspace-optimization/dashboard_checks` of the web app
//! 2026-12). Only reads. A check whose figure the server did not send says so: it is never a pass.
//! Left out: the newest server version (the server would ask Mattermost's update service), the live test of the Site URL (its own button on
//! Web Server) and the checks of licensed features (AD/LDAP, data retention).
use super::list::{friendly, reason};
use super::stats::{FORBIDDEN, number};
use crate::api::Client;
use crate::kit::{self, Tone};
use crate::post_view::clean_to;
use eframe::egui;
use serde_json::Value;

/// From here on the web console recommends Elasticsearch.
const POSTS: u64 = 2_000_000;
const USERS: u64 = 500;
/// The default length of mobile sessions, in hours.
const MOBILE_HOURS: i64 = 720;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Pass,
    Warn,
    /// The server did not send what the check needs.
    Unknown,
}

#[derive(PartialEq, Debug)]
pub struct Check {
    name: &'static str,
    state: State,
    why: String,
}

/// A figure, or why there is none.
type Got<'a> = Result<&'a Value, String>;

fn run(config: Got, ping: Got, counts: Got) -> Vec<Check> {
    use State::{Pass, Unknown, Warn};
    let check = |name, r: Result<(State, String), String>| {
        let (state, why) = r.unwrap_or_else(|why| (Unknown, format!("{why}.")));
        Check { name, state, why }
    };
    let unsent = || "the server did not send this".to_string();
    let setting = |k: &str| config.clone().map(|c| &c["ServiceSettings"][k]);
    vec![
        check("Site URL", setting("SiteURL").and_then(|v| v.as_str().ok_or_else(unsent)).map(|url| match url.trim().to_ascii_lowercase() {
            u if u.is_empty() => (Warn, "No Site URL is set. Links in emails, notifications and integrations need it: set it on Web Server.".into()),
            u if u.starts_with("https://") => (Pass, "The Site URL is set and uses HTTPS. Web Server has a button that tests whether it can be reached.".into()),
            _ => (Warn, "The Site URL does not begin with https://, so what goes through it, passwords included, may not be encrypted.".into()),
        })),
        check("Session lengths", setting("SessionLengthMobileInHours").and_then(|v| v.as_i64().ok_or_else(unsent)).map(|h| match h {
            MOBILE_HOURS => (Warn, format!("Mobile sessions have the default length of {MOBILE_HOURS} hours. Choose lengths that suit your security needs on Session Lengths.")),
            h => (Pass, format!("Mobile sessions were set to {h} hours.")),
        })),
        check("File storage", ping.clone().and_then(|p| p["filestore_status"].as_str().ok_or_else(unsent)).map(|s| match s {
            "OK" => (Pass, "The server can read and write its file storage.".into()),
            _ => (Warn, "The server cannot use its file storage: files cannot be sent or opened. Check File Storage and the server's log.".into()),
        })),
        check("Server account", ping.clone().and_then(|p| p["root_status"].as_bool().ok_or_else(|| "the server tells this to system administrators only".into())).map(|root| match root {
            true => (Warn, "The server runs as root. Run it under an account of its own with fewer rights.".into()),
            false => (Pass, "The server does not run as root.".into()),
        })),
        check("Search", counts.and_then(|c| number(c, "post_count").zip(number(c, "unique_user_count")).ok_or_else(unsent)).and_then(|(posts, users)| {
            let size = format!("{posts} posts and {users} activated users");
            if posts < POSTS && users < USERS {
                return Ok((Pass, format!("{size}: the database's own search is enough.")));
            }
            // what is in use now, not what the settings ask for: a lapsed licence or an engine that is down leaves the database
            Ok(match ping?["ActiveSearchBackend"].as_str().ok_or_else(unsent)? {
                "" | "database" | "none" => (Warn, format!("{size}, and no search engine is in use: searches can be slow. From {POSTS} posts or {USERS} users on, Mattermost recommends Elasticsearch (needs a licence).")),
                engine => (Pass, format!("{size}, searched with {}.", clean_to(engine, 30))),
            })
        })),
    ]
}

/// Runs on a worker thread.
pub fn fetch(c: &Client) -> Result<Vec<Check>, String> {
    let get = |path| c.get_value(path).map_err(|e| e.to_string());
    let config = get("/config");
    if let Err(e) = &config
        && crate::api::status(e) == Some(401)
    {
        return Err(friendly(e, FORBIDDEN));
    }
    // `use_rest_semantics`: an unhealthy server then answers 200 with what is wrong, not a bare 500
    let (ping, counts) = (get("/system/ping?get_server_status=true&use_rest_semantics=true"), get("/analytics/old?name=standard"));
    let [config, ping, counts] = [&config, &ping, &counts].map(|r| r.as_ref().map_err(|e| reason(e)));
    Ok(run(config, ping, counts))
}

/// Demo mode's answer.
pub fn demo() -> Vec<Check> {
    use serde_json::json;
    let config = json!({"ServiceSettings": {"SiteURL": "https://chat.example.com", "SessionLengthMobileInHours": 720}});
    run(Ok(&config), Ok(&json!({"filestore_status": "OK"})), Ok(&json!([{"name": "post_count", "value": 18_204}, {"name": "unique_user_count", "value": 42}])))
}

pub fn draw(ui: &mut egui::Ui, checks: &[Check]) {
    let warnings = checks.iter().filter(|c| c.state == State::Warn).count();
    ui.label(if warnings == 1 { "1 warning".into() } else { format!("{warnings} warnings") });
    ui.add_space(4.0);
    for c in checks {
        let (word, tone) = match c.state {
            State::Pass => ("Pass", Tone::Success),
            State::Warn => ("Warning", Tone::Warn),
            State::Unknown => ("Not checked", Tone::Info),
        };
        kit::banner(ui, tone, &format!("{word} · {}: {}", c.name, c.why));
        ui.add_space(4.0);
    }
    ui.add(egui::Label::new(kit::caption("Not checked here: the newest server version (your server would ask Mattermost's update service) and licensed features such as AD/LDAP and data retention.")).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn states(c: &[Check]) -> Vec<State> {
        c.iter().map(|c| c.state).collect()
    }

    #[test]
    fn each_check_passes_or_warns_for_its_own_reason() {
        use State::{Pass, Unknown, Warn};
        let config = |url: &str, hours: i64| json!({"ServiceSettings": {"SiteURL": url, "SessionLengthMobileInHours": hours}, "ElasticsearchSettings": {"EnableSearching": true}});
        let ping = |files: &str, root: bool, search: &str| json!({"filestore_status": files, "root_status": root, "ActiveSearchBackend": search});
        let counts = |posts: u64, users: u64| json!([{"name": "post_count", "value": posts}, {"name": "unique_user_count", "value": users}]);
        let all = |c: Value, p: Value, n: Value| states(&run(Ok(&c), Ok(&p), Ok(&n)));
        assert_eq!(all(config("https://a.example", 100), ping("OK", false, "database"), counts(POSTS - 1, USERS - 1)), [Pass; 5]);
        assert_eq!(all(config("", 720), ping("UNHEALTHY", true, "none"), counts(POSTS, 1)), [Warn; 5]);
        // Elasticsearch switched on in the settings but not in use is a warning
        assert_eq!(all(config("http://a.example", 1), ping("OK", false, "database"), counts(1, USERS)), [Warn, Pass, Pass, Pass, Warn]);
        assert_eq!(all(config("HTTPS://a.example", 1), ping("OK", false, "elasticsearch"), counts(POSTS, USERS)), [Pass; 5]);
        // the search check needs no settings, and does not guess the engine
        let big = counts(POSTS, USERS);
        assert_eq!(run(Err("x".into()), Ok(&ping("OK", false, "opensearch")), Ok(&big))[4].state, Pass);
        assert_eq!((run(Err("x".into()), Ok(&json!({})), Ok(&big))[4].state, run(Err("x".into()), Err("y".into()), Ok(&big))[4].state), (Unknown, Unknown));
        // nothing sent, or not what was expected, is never a pass
        assert_eq!(all(json!({}), json!({}), json!([])), [Unknown; 5]);
        assert_eq!(all(Value::Null, Value::Null, Value::Null), [Unknown; 5]);
        let none = run(Err("no permission".into()), Err("x".into()), Err("y".into()));
        assert_eq!((states(&none), none[0].why.as_str()), (vec![Unknown; 5], "no permission."));
    }

    #[test]
    fn only_reads_and_a_refusal_of_one_part_leaves_the_others() {
        let (c, log) = super::super::crud::serve(vec![(403, r#"{"message":"no"}"#), (200, r#"{"filestore_status":"UNHEALTHY","status":"UNHEALTHY"}"#), (200, r#"[{"name":"post_count","value":1},{"name":"unique_user_count","value":1}]"#)]);
        use State::{Pass, Unknown, Warn};
        assert_eq!(states(&fetch(&c).unwrap()), [Unknown, Unknown, Warn, Unknown, Pass]);
        assert!(log.lock().unwrap().iter().all(|l| l.starts_with("GET ")), "{log:?}");
        let (c, _) = super::super::crud::serve(vec![(401, "{}")]);
        assert_eq!(fetch(&c), Err("Your session has ended. Sign in again.".into()));
    }
}
