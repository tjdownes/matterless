// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The update check (spec 072, phase 2a): fetch the signed manifest, verify it, say whether a newer version exists. It CHECKS and
//! NOTIFIES only: nothing is written to disk, nothing is installed, nothing is run (that is `update_download` and `update_install`). The rules (signature, parse, version, allow-lists)
//! are in the `update-core` crate, shared with `update-tool`; this file is the network, the schedule and the key guard.
//!
//! The request carries no identity: no cookies (ureq's cookie jar is not compiled in), no token, no server address, no account; the only
//! header that is ours is `User-Agent: matterless/<version>`. It does not depend on a sign-in, so it also runs on the login screen.

use crate::update_install::Staged;
use jiff::{SignedDuration, Timestamp};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use update_core::{Client, MANIFEST_MAX, Offer, SIG_MAX, redirect_ok};

const RELEASES: &str = "https://github.com/tjdownes/matterless/releases";
/// `releases/latest/download/<asset>` is GitHub's own address for an asset of the newest published release (it redirects to that tag).
const MANIFEST_URL: &str = "https://github.com/tjdownes/matterless/releases/latest/download/latest.json";
const SIG_URL: &str = "https://github.com/tjdownes/matterless/releases/latest/download/latest.json.sig";
const MAX_HOPS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(15);

/// Seconds from start-up to the first check, and between checks; after a failed one, to the next try.
pub const FIRST_DELAY: u64 = 30;
pub const INTERVAL: u64 = 24 * 3600;
pub const RETRY: u64 = 3600;

/// What the update check holds: the offer on screen, what is running, and what is kept in the config file.
#[derive(Default)]
pub struct State {
    /// A newer version to tell the user about (never one they skipped).
    pub found: Option<Offer>,
    /// "Later": the banner is hidden until the next launch or until a newer version turns up.
    pub dismissed: bool,
    /// This build has a real update key (`enabled()`); without one nothing is checked.
    pub active: bool,
    pub checking: bool,
    /// The running check was asked for by hand (About), whatever the event says: it ends in a line, and it shows a skipped version.
    pub manual: bool,
    /// When the next automatic check is due.
    pub next_at: Option<std::time::Instant>,
    /// Unix seconds of the last check that got an answer (0: never). Kept in the config file.
    pub last_check: i64,
    /// The version the user chose to skip. Kept in the config file.
    pub skipped: String,
    /// `published_at` of the newest manifest that made an offer: an older one is a replay. Kept in the config file.
    pub seen: String,
    /// The one line a manual check ends with (shown in About).
    pub line: String,
    /// Where "Install update" is.
    pub install: Install,
}

#[derive(Default)]
pub enum Install {
    #[default]
    Idle,
    /// Downloading and checking; setting the flag cancels.
    Busy(Arc<AtomicBool>),
    /// Checked and waiting for "Restart to update".
    Ready(Box<Staged>),
    /// This version's `.deb` is in the Downloads folder as `file`, and the system's installer was asked to open it.
    Opened { version: String, file: String },
    Failed(String),
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Whether this build has a real update key. With the placeholder every check is off (`MATTERLESS_DEBUG` says so once).
pub fn enabled() -> bool {
    let on = !update_core::is_placeholder(crate::update_key::UPDATE_PUBLIC_KEY);
    static SAID: std::sync::Once = std::sync::Once::new();
    if !on {
        SAID.call_once(|| crate::store::debug(|| "update check is off: src/update_key.rs still holds the placeholder key".into()));
    }
    on
}

/// The seconds from `now` until the next automatic check, given when the last one answered.
pub fn delay(last_check: i64, now: i64) -> u64 {
    if last_check <= 0 || last_check > now {
        return FIRST_DELAY; // never checked, or the clock went backwards
    }
    ((last_check + INTERVAL as i64 - now).max(0) as u64).max(FIRST_DELAY)
}

/// "never", "just now", "5 minutes ago", "3 hours ago", "2 days ago".
pub fn age(last_check: i64, now: i64) -> String {
    let s = now - last_check;
    let n = |v: i64, unit: &str| format!("{v} {unit}{} ago", if v == 1 { "" } else { "s" });
    match s {
        _ if last_check <= 0 => "never".into(),
        ..60 => "just now".into(),
        60..3600 => n(s / 60, "minute"),
        3600..86_400 => n(s / 3600, "hour"),
        _ => n(s / 86_400, "day"),
    }
}

/// The page of a release, built from the version (not taken from the manifest).
pub fn release_page(version: &str) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// The address for "Download": the matching file of the offer, or the release page. Checked again here, whatever the manifest said.
pub fn download_page(o: &Offer) -> String {
    if update_core::download_url_ok(&o.asset.url, &o.version) { o.asset.url.clone() } else { release_page(&o.version) }
}

/// This system's names in the manifest: `std::env::consts` (macos, windows, linux; aarch64, x86_64).
pub fn system() -> (&'static str, &'static str) {
    (std::env::consts::OS, std::env::consts::ARCH)
}

/// What one request ends in.
#[derive(Debug, PartialEq)]
pub(crate) enum Step<T> {
    Body(T),
    Redirect(String),
}

/// Follow `start` by hand: every address (the first one and each redirect) must pass `redirect_ok`, at most `MAX_HOPS` redirects.
pub(crate) fn follow<T>(start: &str, mut get: impl FnMut(&str) -> Result<Step<T>, String>) -> Result<T, String> {
    let mut url = start.to_string();
    for _ in 0..=MAX_HOPS {
        if !redirect_ok(&url) {
            return Err("the update server sent the request somewhere it may not go".into());
        }
        match get(&url)? {
            Step::Body(b) => return Ok(b),
            Step::Redirect(to) => url = url::Url::parse(&url).and_then(|u| u.join(&to)).map_err(|_| "the update server sent an unreadable address")?.into(),
        }
    }
    Err("the update server redirected too many times".into())
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .https_only(true)
        .user_agent(format!("matterless/{}", env!("CARGO_PKG_VERSION")))
        .tls_config(tls)
        .build();
    ureq::Agent::new_with_config(config)
}

/// One GET without following redirects.
pub(crate) fn open(agent: &ureq::Agent, url: &str) -> Result<Step<ureq::Body>, String> {
    let r = agent.get(url).call().map_err(|e| crate::clean_to(&e.to_string(), crate::api::ERR_MAX))?;
    let status = r.status();
    if status.is_redirection() {
        let to = r.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("the update server redirected without saying where")?;
        return Ok(Step::Redirect(to.to_string()));
    }
    if !status.is_success() {
        return Err(refusal(status.as_u16(), &status.to_string()));
    }
    Ok(Step::Body(r.into_body()))
}

/// What a refused request is called. 404 is the ordinary answer while the newest release carries no update information (0.5.0 and
/// earlier never did), so it says that instead of a bare number.
fn refusal(code: u16, status: &str) -> String {
    if code == 404 { "the newest release has no update information yet".into() } else { format!("the update server answered {status}") }
}

fn fetch(url: &str, max: usize) -> Result<Vec<u8>, String> {
    if cfg!(test) {
        return Err("a test run does not ask for updates".into());
    }
    let agent = agent(TIMEOUT);
    let mut body = follow(url, |u| open(&agent, u))?;
    body.with_config().limit(max as u64).read_to_vec().map_err(|_| "the update information is too large or was cut off".into())
}

/// The latest date a manifest may carry: a day ahead of this computer's clock (its clock or the signing machine's may be off).
fn latest(now: Timestamp) -> String {
    (now + SignedDuration::from_hours(24)).strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// What a check says of a newer release without a file for this system. `App::on_update` takes it for an answer, not for a failure.
pub const NOT_HERE: &str = "No newer version for this system.";

/// The whole check, for the pool: manifest, signature, then `update_core::evaluate` (which verifies before it parses). `Ok(None)`: up to
/// date; `Err(NOT_HERE)`: a newer one, but not for this system. `seen` is `State::seen`.
/// shortcut: the two files are two requests, so a release published between them fails the signature check (closed: nothing is offered,
/// the next check works).
pub fn check(seen: &str) -> Result<Option<Offer>, String> {
    check_with(fetch, crate::update_key::UPDATE_PUBLIC_KEY, seen)
}

fn check_with(fetch: impl Fn(&str, usize) -> Result<Vec<u8>, String>, key: &str, seen: &str) -> Result<Option<Offer>, String> {
    let manifest = fetch(MANIFEST_URL, MANIFEST_MAX)?;
    let sig = fetch(SIG_URL, SIG_MAX)?;
    let (os, arch) = system();
    let version = env!("CARGO_PKG_VERSION");
    let found = update_core::evaluate(key, &manifest, &sig, &Client { version, os, arch, kind: crate::update_install::kind(), seen, latest: &latest(Timestamp::now()) })?;
    if found.is_none() && update_core::is_newer(version, &update_core::parse_manifest(&manifest)?.version)? {
        return Err(NOT_HERE.into());
    }
    Ok(found)
}

/// The one line a manual check shows when it fails.
pub fn failure_line(why: &str) -> String {
    format!("Could not check for updates: {}", crate::clean_to(why, 160))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_manifest_is_named_and_other_refusals_keep_their_status() {
        assert_eq!(refusal(404, "404 Not Found"), "the newest release has no update information yet");
        assert_eq!(refusal(503, "503 Service Unavailable"), "the update server answered 503 Service Unavailable");
        assert_eq!(failure_line(&refusal(404, "404 Not Found")), "Could not check for updates: the newest release has no update information yet");
    }

    fn offer(version: &str) -> Offer {
        let (os, arch) = system();
        let a = update_core::Asset { os: os.into(), arch: arch.into(), kind: "dmg".into(), url: format!("https://github.com/tjdownes/matterless/releases/download/v{version}/matterless-{version}-arm64.dmg"), sha256: "ab".repeat(32), size: 5 };
        Offer { version: version.into(), published_at: String::new(), notes: "n".into(), asset: a }
    }

    #[test]
    fn the_placeholder_key_never_verifies() {
        // the guard cannot be talked round: the all-zero placeholder never verifies, even with a well-formed signature
        let zero = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        assert!(update_core::is_placeholder(zero) && update_core::verify(zero, b"{}", "A".repeat(86).as_bytes()).is_err());
    }

    #[test]
    fn the_check_urls_pass_their_own_allow_list() {
        assert!(redirect_ok(MANIFEST_URL) && redirect_ok(SIG_URL));
        assert!(url::Url::parse(RELEASES).is_ok_and(|u| u.host_str() == Some("github.com") && u.path() == "/tjdownes/matterless/releases"));
    }

    #[test]
    fn a_manifest_may_be_a_day_ahead_of_this_clock() {
        let now = Timestamp::from_second(1_798_761_599).unwrap();
        assert_eq!((now.to_string().as_str(), latest(now).as_str()), ("2026-12-31T23:59:59Z", "2027-01-01T23:59:59Z"));
    }

    /// The whole check with a key of its own: what the app remembers, its clock and its key all reach the rules.
    #[test]
    fn the_check_refuses_a_replayed_a_future_and_a_foreign_manifest() {
        let (private, public) = update_core::keypair([7; 32]);
        let day = |days: i64| (Timestamp::now() + SignedDuration::from_hours(24 * days)).strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
        let check = |published_at: &str, key: &str, seen: &str| {
            let m = update_core::Manifest { schema: 1, version: "99.0.0".into(), published_at: published_at.into(), release_notes: String::new(), assets: vec![offer("99.0.0").asset] };
            let m = serde_json::to_vec(&m).unwrap();
            let sig = update_core::sign(&private, &m).unwrap().into_bytes();
            check_with(|url, _| Ok(if url == SIG_URL { sig.clone() } else { m.clone() }), key, seen)
        };
        let (old, new) = (day(-2), day(-1));
        assert!(check(&old, &public, "").is_ok() && check(&new, &public, &old).is_ok() && check(&new, &public, &new).is_ok());
        assert_eq!(check(&old, &public, &new).err().as_deref(), Some(update_core::OLDER));
        assert!(check(&day(3), &public, "").is_err_and(|e| e.contains("future")));
        assert!(check(&new, &update_core::keypair([8; 32]).1, "").is_err_and(|e| e.contains("signature")));
    }

    #[test]
    fn a_newer_release_without_a_file_for_this_system_is_told_from_no_newer_one() {
        let (private, public) = update_core::keypair([7; 32]);
        let check = |version: &str, kind: &str| {
            let asset = update_core::Asset { kind: kind.into(), ..offer(version).asset };
            let m = update_core::Manifest { schema: 1, version: version.into(), published_at: "2026-12-21T10:00:00Z".into(), release_notes: String::new(), assets: vec![asset] };
            let m = serde_json::to_vec(&m).unwrap();
            let sig = update_core::sign(&private, &m).unwrap().into_bytes();
            check_with(|url, _| Ok(if url == SIG_URL { sig.clone() } else { m.clone() }), &public, "")
        };
        assert_eq!(check("99.0.0", "store").unwrap_err(), NOT_HERE);
        assert_eq!(check(env!("CARGO_PKG_VERSION"), "store").unwrap(), None);
        assert_eq!(check("0.0.1", "dmg").unwrap(), None);
    }

    #[test]
    fn the_schedule_is_a_day_with_a_short_first_delay() {
        let now = 1_800_000_000;
        assert_eq!(delay(0, now), FIRST_DELAY);
        assert_eq!(delay(now + 500, now), FIRST_DELAY); // a clock that went backwards
        assert_eq!(delay(now - 100, now), INTERVAL - 100);
        assert_eq!(delay(now - INTERVAL as i64 - 5, now), FIRST_DELAY); // overdue: soon, not at once
        assert_eq!(delay(now - INTERVAL as i64 + 10, now), FIRST_DELAY);
    }

    #[test]
    fn the_age_reads_plainly() {
        let now = 1_800_000_000;
        for (ago, want) in [(0, "just now"), (59, "just now"), (60, "1 minute ago"), (3599, "59 minutes ago"), (3600, "1 hour ago"), (86_399, "23 hours ago"), (86_400, "1 day ago"), (3 * 86_400, "3 days ago")] {
            assert_eq!(age(now - ago, now), want);
        }
        assert_eq!(age(0, now), "never");
        assert_eq!(age(now + 1000, now), "just now"); // a clock that went backwards
    }

    #[test]
    fn a_download_that_left_the_allow_list_falls_back_to_the_release_page() {
        let mut o = offer("0.5.0");
        assert_eq!(download_page(&o), o.asset.url);
        o.asset.url = "https://evil.example/x.dmg".into();
        assert_eq!(download_page(&o), "https://github.com/tjdownes/matterless/releases/tag/v0.5.0");
        assert!(crate::markdown::opener_url(&release_page("0.5.0")).is_some());
    }

    #[test]
    fn redirects_are_followed_only_inside_the_allow_list_and_only_so_far() {
        let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r";
        let chain = |hops: Vec<&'static str>| {
            let mut seen = Vec::new();
            let mut it = hops.into_iter();
            let r = follow(MANIFEST_URL, |u| {
                seen.push(u.to_string());
                Ok(match it.next() {
                    Some("body") => Step::Body(b"ok".to_vec()),
                    Some(h) => Step::Redirect(h.to_string()),
                    None => Step::Body(b"end".to_vec()),
                })
            });
            (r, seen)
        };
        // the real chain: latest/download -> download/v0.5.0 -> CDN
        let (r, seen) = chain(vec!["https://github.com/tjdownes/matterless/releases/download/v0.5.0/latest.json", cdn, "body"]);
        assert_eq!((r, seen.len()), (Ok(b"ok".to_vec()), 3));
        // a relative redirect stays on the host and is checked like any other
        let (r, _) = chain(vec!["/tjdownes/matterless/releases/download/v0.5.0/latest.json", "body"]);
        assert_eq!(r, Ok(b"ok".to_vec()));
        let (r, _) = chain(vec!["/evil/repo/releases/download/v1/latest.json", "body"]);
        assert!(r.is_err());
        // refused: another host, plain http, a login, a port; and the request for it is never made
        for bad in ["https://evil.example/latest.json", "http://release-assets.githubusercontent.com/x", "https://a@release-assets.githubusercontent.com/x", "https://release-assets.githubusercontent.com:8443/x", "file:///etc/passwd", "https://github.com/evil/x"] {
            let (r, seen) = chain(vec![bad, "body"]);
            assert!(r.is_err() && seen.len() == 1, "{bad}");
        }
        // a loop of redirects ends
        let (r, seen) = chain(vec![cdn; 10]);
        assert!(r.is_err() && seen.len() == MAX_HOPS + 1);
        // an error from the request is passed on
        assert_eq!(follow(MANIFEST_URL, |_| Err::<Step<Vec<u8>>, _>("down".into())), Err("down".into()));
    }

    #[test]
    fn the_failure_line_is_one_short_clean_line() {
        let l = failure_line(&format!("bad\n\u{202e}{}", "x".repeat(500)));
        assert!(l.starts_with("Could not check for updates: ") && !l.contains(['\n', '\u{202e}']) && l.chars().count() < 200);
    }
}
