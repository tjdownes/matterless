// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use crate::sync::lock;
use crate::draftsync::{Remote, ServerDraft};
use crate::{clean_to, forms::{self, Choice}, interact::Lookup};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};
use std::net::TcpStream;
use std::{collections::{HashMap, HashSet}, error::Error, io, time::{Duration, Instant}};
use tungstenite::{Message, stream::MaybeTlsStream};

mod live;
mod media;
mod types;
pub use live::*;
pub use media::*;
pub use types::*;

pub(crate) type R<T> = Result<T, Box<dyn Error>>;

/// Ids from the server are 26 letters/digits (a built-in sidebar category: `direct_messages_<user>_<team>`, 69); refuse anything else before
/// putting it in a URL path or query.
pub fn safe_id(id: &str) -> R<&str> {
    if !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        Ok(id)
    } else {
        Err(format!("unexpected id {id:?} from the server").into())
    }
}

/// Longest server error text shown (characters): the status line is laid out every frame.
pub const ERR_MAX: usize = 300;
/// Most posts a pinned list keeps, and most saved-post ids kept from my preferences.
pub const LIST_MAX: usize = 100;
pub const FLAGS_MAX: usize = 5000;

/// At most this many of my teams are used (the rail, the icon fetches).
const MAX_TEAMS: usize = 200;

/// The HTTP verb to use for `method`: only these five are sent, anything else is a GET. The body (or none) never changes the verb: a POST or PUT without one sends `{}`.
fn verb(method: &str) -> &'static str {
    match method {
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "PATCH" => "PATCH",
        _ => "GET",
    }
}

/// The body that saves or unsaves one post: my preference list `[{user_id, category, name, value}]`. Both ids are checked.
fn flag_body(me: &str, post: &str) -> R<Value> {
    Ok(json!([{"user_id": safe_id(me)?, "category": "flagged_post", "name": safe_id(post)?, "value": "true"}]))
}

/// The body that makes a channel my favorite (or, sent to the delete endpoint, takes it back): `favorite_channel` preference, name = channel id.
fn favorite_body(me: &str, channel: &str) -> R<Value> {
    Ok(json!([{"user_id": safe_id(me)?, "category": "favorite_channel", "name": safe_id(channel)?, "value": "true"}]))
}

/// Notify props that mute (`mark_unread: mention`, as the web app does) or unmute a channel. The server merges them into the member's other props.
fn mute_props(muted: bool) -> Value {
    json!({"mark_unread": if muted { "mention" } else { "all" }})
}

/// Collapsed reply threads (spec 035): the request paths. Ids are checked; `me` stands for my own id as everywhere in API v4.
pub const THREADS_PER_PAGE: usize = 25;

/// The list of threads I follow in a team, newest activity first; `before` (a thread id, or "") asks for the ones older than that thread.
pub fn threads_url(team: &str, before: &str, unread: bool) -> R<String> {
    let mut u = format!("/users/me/teams/{}/threads?per_page={THREADS_PER_PAGE}&extended=true&unread={unread}", safe_id(team)?);
    if !before.is_empty() {
        u.push_str(&format!("&before={}", safe_id(before)?));
    }
    Ok(u)
}

/// Overwrite the channel counts of one object with the `_root` ones (replies not counted), where the server sends them.
fn rooted(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    for key in ["total_msg_count", "msg_count", "mention_count"] {
        if let Some(n) = o.get(&format!("{key}_root")).cloned() {
            o.insert(key.into(), n);
        }
    }
}

/// `/threads/{id}` plus a suffix ("", "/following", "/read/{ms}") for one thread.
pub fn thread_path(team: &str, thread: &str, suffix: &str) -> R<String> {
    Ok(format!("/users/me/teams/{}/threads/{}{suffix}", safe_id(team)?, safe_id(thread)?))
}

/// How many public channels the browser keeps at most; the filter box asks the server for the rest.
pub const BROWSE_MAX: usize = 5000;

/// Every page of a list of channels up to `BROWSE_MAX`, and a sentence when it is not the whole list: it was cut there, or a later page
/// failed (what was read is kept). Ends at a page that is not full or brings nothing new (a server that ignores the page number).
fn all_pages(mut page: impl FnMut(usize) -> R<Vec<Channel>>) -> R<(Vec<Channel>, Option<String>)> {
    let (mut all, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for n in 0..BROWSE_MAX / BROWSE_PAGE {
        let rows = match page(n) {
            Err(e) if n > 0 => return Ok((all, Some(format!("Some archived channels are missing: {e}")))),
            r => r?,
        };
        let (full, before) = (rows.len() >= BROWSE_PAGE, all.len());
        all.extend(rows.into_iter().filter(|c| seen.insert(c.id.clone())));
        if !full || all.len() == before {
            return Ok((all, None));
        }
    }
    Ok((all, Some(format!("Only the first {BROWSE_MAX} archived channels are listed."))))
}
/// Channels per page of the browser (the server's own maximum `per_page`).
pub const BROWSE_PAGE: usize = 200;

/// Posts per request; a full page means there may be more.
pub const PAGE: usize = 60;
/// Thread replies read per request.
pub const THREAD_PAGE: usize = 200;
/// Posts (root included) kept from a thread at first; each "Load earlier replies" keeps this many more.
pub const THREAD_CAP: usize = 1000;
/// The most requests one thread fetch makes.
pub const THREAD_MAX_PAGES: usize = 50;

#[derive(Clone)]
pub struct Client {
    base: String,
    token: String,
    agent: ureq::Agent,
    /// Answers of `roles_kept`, by path; lives and dies with the sign-in.
    kept: Arc<Mutex<HashMap<String, Value>>>,
    /// Collapsed reply threads are on for me (decided at sign-in): channels, unread counts and read marks are about root posts only.
    /// Shared by every clone, so a changed preference reaches the live connection too.
    pub crt: Arc<AtomicBool>,
    /// The id of the live connection, sent with draft writes so that the server does not echo them back to me.
    conn: Arc<Mutex<String>>,
    /// Mattermost answered some request with 401 since this was last cleared: my session may be over (`worker::live_events` finds out).
    pub refused: Arc<AtomicBool>,
    /// The posts `send` was answered with, so that `arrived` never takes one message for another with the same text.
    sent: Arc<Mutex<std::collections::HashSet<String>>>,
}

/// Most time a usual request may take.
const USUAL: Duration = Duration::from_secs(30);
/// A download of any length goes on while something comes at least this often.
const SILENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });

/// Turn what the user typed into a base URL (`https://host[:port][/path]`), or say why it is unusable.
/// Only https is accepted (http only for localhost), so the password and token never cross the network in the clear.
pub fn normalize(input: &str) -> R<String> {
    let s = input.trim();
    let has_scheme = s.split_once("://").is_some_and(|(sch, _)| !sch.is_empty() && sch.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    let u = url::Url::parse(&if has_scheme { s.to_string() } else { format!("https://{s}") }).map_err(|e| format!("not a valid server address: {e}"))?;
    let host = u.host_str().ok_or("the server address has no host")?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    match u.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err("use https:// (plain http is only allowed for localhost)".into()),
        other => return Err(format!("unsupported address type {other}://").into()),
    }
    if !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        return Err("the server address must not contain a login, ?query or #fragment".into());
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// 30 s per request, and never follow redirects: the API does not redirect, and a redirect could move credentials to another URL.
/// `refused` is set by every 401 of Mattermost's own, whichever thread asked: `worker::live_events` alone decides what it means.
fn agent(base: &str, refused: Arc<AtomicBool>, connect: Option<Duration>) -> ureq::Agent {
    let note = move |req: ureq::http::Request<ureq::SendBody>, next: ureq::middleware::MiddlewareNext| {
        // the image proxy passes the other site's status on, under Mattermost's own header (`imageproxy/local.go`, `ServeImage`)
        let third_party = req.uri().path().ends_with("/api/v4/image");
        let r = next.handle(req)?;
        refused.fetch_or(!third_party && own_401(&r), Ordering::Relaxed);
        Ok(r)
    };
    // Trust what the operating system trusts (including a company CA installed on this computer), not a built-in list.
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::new_with_config(ureq::Agent::config_builder().timeout_global(Some(USUAL)).timeout_connect(connect).max_redirects(0).proxy(proxy_for(base, ureq::Proxy::try_from_env())).tls_config(tls).middleware(note).build())
}

/// An answer from Mattermost, not from a gateway in front of it: it puts its version on every one, also on a refusal (seen on 12.2.1).
fn own(r: &ureq::http::Response<ureq::Body>) -> bool {
    r.headers().contains_key("x-version-id")
}

fn own_401(r: &ureq::http::Response<ureq::Body>) -> bool {
    r.status() == 401 && own(r)
}

/// No proxy for plain http (localhost only, see `normalize`): ureq would hand it the password and token unencrypted.
fn proxy_for(base: &str, env: Option<ureq::Proxy>) -> Option<ureq::Proxy> {
    env.filter(|_| !base.starts_with("http:"))
}

/// True for a 4xx that will fail the same way every time (bad request, not found); not for timeouts or rate limits.
pub fn is_client_error(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(s)) if (400..500).contains(s) && !matches!(s, 401 | 403 | 408 | 429))
}

/// A change that was answered by nothing readable, or by a failing server or gateway: it may have been carried out all the same.
pub fn may_have_happened(e: &(dyn Error + 'static)) -> bool {
    e.is::<ureq::Error>() || matches!(status(&e.to_string()), Some(500 | 502..=504))
}

/// How long `Client::send` goes on after a lost answer (the server knows a pending id for 30 s, and the ordered worker waits), and how long one
/// try and each request of a look may take.
const SEND_WINDOW: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 28 });
const SEND_TRY: Duration = Duration::from_secs(15);
const SEND_LOOK: Duration = Duration::from_secs(5);
/// A message first tried this long ago (ms) is a retry, or waited behind another request: `Client::send` looks for it first.
const SEND_LATE_MS: i64 = 5000;
/// How much earlier (ms) than the first try a post may be dated and still be it: the server tells its time in whole seconds, and late.
const SEND_SLACK_MS: i64 = 5000;

/// A message with images as the author wrote it, to compare two of them: a server with an image proxy rewrites each address to its own
/// `/api/v4/image?url=…` in what it returns, and writes others anew (`PostWithProxyAddedToImageURLs`), so escapes are resolved on both sides.
/// shortcut: an address without a scheme or with `&amp;` in it still differs.
fn unproxied(text: &str) -> String {
    const PROXY: &str = "/api/v4/image?url=";
    if !text.contains("![") {
        return text.into();
    }
    let decoded = |s: &str| url::form_urlencoded::parse(s.as_bytes()).next().map(|(k, _)| k.into_owned()).unwrap_or_default();
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once(PROXY) {
        let host = before.rfind("://").filter(|i| !before[*i..].contains(|c: char| c.is_whitespace() || "()<>".contains(c)));
        out += host.map_or(before, |i| before[..i].trim_end_matches(|c: char| c.is_ascii_alphabetic()));
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || "-_.~%+".contains(c))).unwrap_or(after.len());
        out += &decoded(&after[..end]);
        rest = &after[end..];
    }
    out += rest;
    decoded(&out.replace('\\', "").replace('+', "%2B").replace('&', "%26").replace('=', "%3D"))
}

/// The request may have been carried out although no answer says so. `lost`: an earlier one was, so also "I am still at it" (a 500) and
/// not reaching the server leave it open.
fn answer_lost(e: &(dyn Error + 'static), lost: bool) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, HostUnreachable, NetworkUnreachable};
    use ureq::{Error as E, Timeout};
    match e.downcast_ref::<E>() {
        Some(E::StatusCode(s)) => lost && *s >= 500,
        Some(E::HostNotFound | E::ConnectionFailed | E::Tls(_) | E::Rustls(_) | E::Timeout(Timeout::Resolve | Timeout::Connect)) => lost,
        Some(E::Io(io)) if matches!(io.kind(), ConnectionRefused | HostUnreachable | NetworkUnreachable) => lost,
        Some(_) => true,
        None => match status(&e.to_string()) {
            Some(500) => lost,
            s => matches!(s, Some(502..=504)),
        },
    }
}

/// Longest wait a server's `Retry-After` can ask of us.
const RETRY_AFTER_MAX: u64 = 60;

/// HTTP 429. Mattermost's rate limiter refuses before the request is handled. The wait is what the server asked, bounded.
#[derive(Debug)]
pub struct RateLimited(pub Duration);

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "429 Too Many Requests: the server is busy (rate limit), try again in {} s", self.0.as_secs())
    }
}

impl Error for RateLimited {}

/// The server said no: its words, as every caller shows them, and its own name for the reason (`model.config.is_valid.site_url.app_error`).
#[derive(Debug)]
pub struct Refusal {
    pub id: String,
    text: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl Error for Refusal {}

/// The HTTP status of a refusal in words (`Refusal` and `RateLimited` begin with it), which is how errors reach the window. None for any other
/// text, also for ureq's own ("http status: 404").
pub fn status(error: &str) -> Option<u16> {
    error.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok().filter(|n| (100..600).contains(n))
}

/// `Retry-After` (seconds or an HTTP date, read against the answer's `Date`), else `X-RateLimit-Reset`, else 5 s; 1..=`RETRY_AFTER_MAX`.
fn retry_after(h: &ureq::http::HeaderMap) -> Duration {
    let text = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let date = |k: &str| text(k).and_then(crate::priority::parse_http_date);
    let secs = text("retry-after")
        .and_then(|v| v.parse::<u64>().ok())
        .or_else(|| {
            let (until, now) = (date("retry-after")?, date("date")?);
            Some((until.saturating_sub(now).max(0) / 1000) as u64)
        })
        .or_else(|| text("x-ratelimit-reset").and_then(|v| v.parse().ok()));
    Duration::from_secs(secs.unwrap_or(5).clamp(1, RETRY_AFTER_MAX))
}

/// For requests made with `http_status_as_error(false)`: 429 becomes `RateLimited`, any other non-2xx the usual `ureq` status error. A 404 often
/// means "there is none", so one that is not Mattermost's own is another error: what is there would be taken for nothing and written over.
fn checked(r: ureq::http::Response<ureq::Body>) -> R<ureq::http::Response<ureq::Body>> {
    match r.status() {
        s if s.is_success() => Ok(r),
        s if s.as_u16() == 429 => Err(RateLimited(retry_after(r.headers())).into()),
        s if s.as_u16() == 404 && !own(&r) => Err(ureq::Error::Other("a 404 that is not from Mattermost, perhaps from a proxy in front of it".into()).into()),
        s => Err(ureq::Error::StatusCode(s.as_u16()).into()),
    }
}

/// The server's own clock, from the answer's `Date` header (milliseconds).
fn clock(r: &ureq::http::Response<ureq::Body>) -> Option<i64> {
    r.headers().get("date").and_then(|d| d.to_str().ok()).and_then(crate::priority::parse_http_date)
}

/// Sleep for `d`, looking at `stopped` often; false when it stopped.
pub fn pause(d: Duration, stopped: impl Fn() -> bool) -> bool {
    let end = std::time::Instant::now() + d;
    while !stopped() {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(200)));
    }
    false
}

/// Seconds each sign-in step (login, `me`, `teams`) may take. They run on a thread of their own (`worker::begin`), which stops after its
/// current call once a newer attempt started (`worker::stale`).
const SIGN_IN_SECS: u64 = 10;

/// True when the server could not be reached or its gateway failed (no route, DNS, refused, timed out, HTTP 5xx such as 502/503/504).
pub fn is_unreachable(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::StatusCode(500..=599)))
}

/// True when the error is an HTTP 401 (bad or expired credentials).
pub fn is_unauthorized(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(401)))
}

impl Client {
    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn crt(&self) -> bool {
        self.crt.load(Ordering::Relaxed)
    }

    /// Reuse a saved session token. Nothing is checked here: the first request (`me`) fails with 401 if it has expired.
    pub fn from_token(url: &str, token: &str) -> R<Self> {
        let base = normalize(url)?;
        let refused = Arc::<AtomicBool>::default();
        Ok(Self { agent: agent(&base, refused.clone(), None), base, token: token.to_string(), kept: Default::default(), crt: Default::default(), conn: Default::default(), refused, sent: Default::default() })
    }

    pub fn logout(&self) -> R<()> {
        let _: Value = self.post("/users/logout", json!({}))?;
        Ok(())
    }

    pub fn login(url: &str, user: &str, pass: &str, mfa: &str) -> R<Self> {
        Self::sign_in(url, "/users/login", json!({"login_id": user, "password": pass, "token": mfa.trim()}))
    }

    /// POST the credentials and take the session token from the `Token` header.
    fn sign_in(url: &str, path: &str, body: Value) -> R<Self> {
        let mut c = Self::from_token(url, "")?;
        let mut resp = c
            .agent
            .post(format!("{}/api/v4{path}", c.base))
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(SIGN_IN_SECS)))
            .build()
            .send_json(body)?;
        if !resp.status().is_success() {
            // Mattermost explains failures in a JSON body: {"id": "...", "message": "..."}
            let v: Value = resp.body_mut().read_json().unwrap_or_default();
            return Err(crate::clean_to(&format!("{}: {} ({})", resp.status(), v["message"].as_str().unwrap_or("login failed"), v["id"].as_str().unwrap_or("?")), ERR_MAX).into());
        }
        c.token = resp.headers().get("Token").ok_or("no token in login response")?.to_str()?.to_string();
        Ok(c)
    }

    /// What a signed-out client may read of the server's settings (the sign-in services it offers).
    pub fn public_config(url: &str) -> R<(String, Value)> {
        let base = normalize(url)?;
        let v = agent(&base, Default::default(), None).get(format!("{base}/api/v4/config/client?format=old")).config().timeout_global(Some(Duration::from_secs(SIGN_IN_SECS))).build().call()?.body_mut().read_json()?;
        Ok((base, v))
    }

    /// Trade the one-time code of a browser sign-in (`sso`) for a session. The server consumes the code.
    pub fn login_desktop(url: &str, code: &str) -> R<Self> {
        Self::sign_in(url, "/users/login/desktop_token", json!({"token": code}))
    }

    /// An authorised GET with its own time limit; 429 and other refusals are errors (see `checked`).
    fn fetch(&self, path: &str, limit: Duration) -> R<ureq::http::Response<ureq::Body>> {
        checked(self.agent.get(format!("{}/api/v4{path}", self.base)).config().http_status_as_error(false).timeout_global(Some(limit)).timeout_per_read(Some(SILENCE)).build().header("Authorization", format!("Bearer {}", self.token)).call()?)
    }

    /// A small file: at most `max` bytes (a longer one is an error, never a truncated success).
    fn bytes(&self, path: &str, limit: Duration, max: u64) -> R<Vec<u8>> {
        Ok(self.fetch(path, limit)?.body_mut().with_config().limit(max).read_to_vec()?)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        self.get_within(path, 30)
    }

    /// A GET that gives up after `secs` (the sign-in steps use `SIGN_IN_SECS`, so a hung server cannot hold up the next attempt for long).
    fn get_within<T: DeserializeOwned>(&self, path: &str, secs: u64) -> R<T> {
        Ok(self.fetch(path, Duration::from_secs(secs))?.body_mut().read_json()?)
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> R<T> {
        let r = self.agent.post(format!("{}/api/v4{path}", self.base)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).send_json(body)?;
        let mut r = checked(r)?;
        Ok(r.body_mut().read_json()?)
    }

    /// Per-channel read state for one team: how many messages I've seen and how many mentioned me.
    pub fn members(&self, team: &str) -> R<Vec<Member>> {
        self.get_rooted(&format!("/users/me/teams/{}/channels/members", safe_id(team)?))
    }

    /// My channels of all teams and my part in each (without direct and group messages, which every team's list has).
    pub fn away(&self) -> R<std::collections::HashMap<String, crate::notifprefs::Away>> {
        Ok(crate::notifprefs::Away::join(self.get_rooted("/users/me/channels")?, self.memberships()?))
    }

    /// My part in every channel of every team, direct and group messages included (at most `FLAGS_MAX`).
    pub fn memberships(&self) -> R<Vec<Member>> {
        const PER_PAGE: usize = 200; // the server's maximum
        let mut members: Vec<Member> = vec![];
        for page in 0..FLAGS_MAX / PER_PAGE {
            let ms: Vec<Member> = self.get_rooted(&format!("/users/me/channel_members?page={page}&per_page={PER_PAGE}"))?;
            let last = ms.len() < PER_PAGE;
            members.extend(ms);
            if last {
                break;
            }
        }
        Ok(members)
    }

    /// A list of channels or memberships; with collapsed reply threads its counts are replaced by the root ones (`rooted`).
    fn get_rooted<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        if !self.crt() {
            return self.get(path);
        }
        let mut v: Value = self.get(path)?;
        v.as_array_mut().into_iter().flatten().for_each(rooted);
        Ok(serde_json::from_value(v)?)
    }

    /// One channel object from an answer; with collapsed reply threads its counts are the root ones, like the list's.
    fn channel_of(&self, mut v: Value) -> R<Channel> {
        if self.crt() {
            rooted(&mut v);
        }
        Ok(serde_json::from_value(v)?)
    }

    /// Presence of these users: (user id, status text), asked 100 at a time. Ids that are not valid are skipped (one odd id must not cost everyone
    /// their dot); a request that fails just leaves out its part. Someone an answer leaves out has an empty status: a server with statuses switched
    /// off answers with an empty list, and that is an answer too (notifications wait for mine).
    pub fn statuses(&self, ids: &[String]) -> Vec<(String, String, Option<i64>)> {
        let ids: Vec<&str> = ids.iter().filter_map(|i| safe_id(i).ok()).collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            match self.post::<Value>("/users/status/ids", json!(chunk)) {
                Ok(v @ (Value::Array(_) | Value::Null)) => {
                    let a = v.as_array().map_or(&[][..], Vec::as_slice);
                    let from = out.len();
                    out.extend(a.iter().filter_map(|s| Some((s["user_id"].as_str()?.to_string(), s["status"].as_str()?.chars().take(16).collect::<String>(), s["dnd_end_time"].as_i64()))));
                    let known: HashSet<String> = out[from..].iter().map(|s| s.0.clone()).collect();
                    out.extend(chunk.iter().filter(|i| !known.contains(**i)).map(|i| (i.to_string(), String::new(), None)));
                }
                Ok(_) => {}
                Err(e) if e.is::<RateLimited>() => break, // do not keep hammering: the next poll asks again
                Err(_) => {}
            }
        }
        out
    }

    /// Set my own presence: "online", "away", "dnd" or "offline" (kept until I change it; the server may also set away by itself).
    pub fn set_status(&self, my_id: &str, status: &str) -> R<()> {
        if !["online", "away", "dnd", "offline"].contains(&status) {
            return Err("unknown status".into());
        }
        self.call("PUT", &format!("/users/{}/status", safe_id(my_id)?), Some(json!({"user_id": my_id, "status": status}))).map(drop)
    }

    /// Do Not Disturb until `end` (unix seconds), or until I change it.
    pub fn set_dnd(&self, my_id: &str, end: Option<i64>) -> R<()> {
        self.call("PUT", &format!("/users/{}/status", safe_id(my_id)?), Some(crate::custom_status::dnd_body(my_id, end)))?;
        Ok(())
    }

    /// Set (`Some(body)`, built by `custom_status::set_body`) or clear my custom status.
    pub fn set_custom(&self, body: Option<Value>) -> R<()> {
        match body {
            Some(b) => self.call("PUT", "/users/me/status/custom", Some(b)),
            None => self.call("DELETE", "/users/me/status/custom", None),
        }?;
        Ok(())
    }

    /// The slash commands I can use in a team (built-in and custom, those that offer autocomplete): the server's raw list, read by `commands.rs`.
    pub fn commands(&self, team: &str) -> R<Value> {
        self.call("GET", &format!("/teams/{}/commands/autocomplete", safe_id(team)?), None)
    }

    /// People matching `name` for `@` completion: (in this channel, not in it), each at most 20, entries that do not parse are skipped.
    pub fn autocomplete_users(&self, team: &str, channel: &str, name: &str) -> R<(Vec<Me>, Vec<Me>)> {
        let q = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>();
        let v: Value = self.get(&format!("/users/autocomplete?in_team={}&in_channel={}&name={q}", safe_id(team)?, safe_id(channel)?))?;
        Ok((parse_people(&v, "users"), parse_people(&v, "out_of_channel")))
    }

    /// Channels of a team matching `name` for `~` completion (public ones, and private ones I am in), at most 20.
    pub fn autocomplete_channels(&self, team: &str, name: &str) -> R<Vec<Channel>> {
        let q = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>();
        let v: Value = self.get(&format!("/teams/{}/channels/autocomplete?name={q}", safe_id(team)?))?;
        Ok(parse_completable_channels(&v))
    }

    /// Run a slash command typed in a channel (or a thread: `root` is its root post id, "" for none). The answer is the server's raw response.
    pub fn execute_command(&self, team: &str, channel: &str, root: &str, command: &str) -> R<Value> {
        let mut body = json!({"channel_id": safe_id(channel)?, "team_id": safe_id(team)?, "command": command});
        if !root.is_empty() {
            body["root_id"] = json!(safe_id(root)?);
        }
        self.call("POST", "/commands/execute", Some(body))
    }

    /// Press a card's button or choose in its menu. The answer carries the `trigger_id` a form would use.
    pub fn post_action(&self, c: &crate::interact::Click) -> R<Value> {
        if !crate::interact::valid_action_id(&c.action) {
            return Err("unexpected action id".into());
        }
        let mut body = json!({});
        if !c.cookie.is_empty() {
            body["cookie"] = json!(c.cookie);
        }
        if let Some(s) = &c.selected {
            body["selected_option"] = json!(s);
        }
        self.call("POST", &format!("/posts/{}/actions/{}", safe_id(&c.post)?, c.action), Some(body))
    }

    /// Send an integration's form (or that it was cancelled). The server answers an object; anything else did not get there.
    pub fn submit_dialog(&self, body: Value) -> R<Value> {
        listing(self.call("POST", "/actions/dialogs/submit", Some(body))?)
    }

    /// The choices a menu searches for: the integration's own, people of a team, or its channels.
    pub fn dialog_lookup(&self, what: Lookup) -> R<Vec<Choice>> {
        Ok(match what {
            Lookup::Form(body) => forms::options(&listing(self.call("POST", "/actions/dialogs/lookup", Some(body))?)?["items"]),
            Lookup::People { team, term } => self.search_people(&team, &term)?.into_iter().map(|u| (clean_to(format!("{}  {} {}", u.username, u.first_name, u.last_name).trim(), 60), u.id)).collect(),
            Lookup::Channels { team, term } => self.autocomplete_channels(&team, &term)?.into_iter().map(|c| (clean_to(&c.display_name, 60), c.id)).collect(),
        })
    }

    /// Press a button in a form; the answer is the trigger id of the form it opens.
    pub fn execute_dialog(&self, body: Value) -> R<String> {
        Ok(listing(self.call("POST", "/actions/dialogs/execute", Some(body))?)?["trigger_id"].as_str().unwrap_or("").to_string())
    }

    /// Tell the server I am typing in a channel, or (`root` not empty) in a thread of it (best effort; the caller ignores failure).
    pub fn typing(&self, channel: &str, root: &str) -> R<()> {
        let _: Value = self.post("/users/me/typing", json!({"channel_id": channel, "parent_id": root}))?;
        Ok(())
    }

    /// Mark a channel read. The answer carries the time I had last viewed it BEFORE this call (`last_viewed_at_times`), which is where
    /// the "New messages" line goes (spec 028); None if the server did not say.
    pub fn mark_read(&self, channel: &str) -> R<Option<i64>> {
        let v: Value = self.post("/channels/members/me/view", json!({"channel_id": channel, "collapsed_threads_supported": self.crt()}))?;
        Ok(v["last_viewed_at_times"][channel].as_i64())
    }

    /// Make this post and all newer ones in its channel unread for me (`POST /users/{me}/posts/{post}/set_unread`).
    pub fn set_unread(&self, me: &str, post: &str) -> R<UnreadAt> {
        let mut v = self.call("POST", &format!("/users/{}/posts/{}/set_unread", safe_id(me)?, safe_id(post)?), Some(json!({"collapsed_threads_supported": self.crt()})))?;
        if self.crt() {
            rooted(&mut v);
        }
        Ok(serde_json::from_value(v)?)
    }

    /// One page (from 0) of posts matching `terms`, newest first, at most `PER_PAGE`, and whether the page was full. With a team: its
    /// channels I am in; with none: all my teams (and archived channels when `include_deleted`). The server understands `from:`, `in:`,
    /// `on:`, `before:`, `after:`, quotes, `-` and `*` itself.
    pub fn search_posts(&self, team: Option<&str>, terms: &str, page: u32, include_deleted: bool, tz_offset: i32) -> R<(Vec<Post>, bool)> {
        // no team: the search across all my teams (newer servers); an older one answers with an error, which the window shows
        let path = match team {
            Some(t) => format!("/teams/{}/posts/search", safe_id(t)?),
            None => "/posts/search".to_string(),
        };
        let l: PostList = self.post(&path, crate::searchq::request_body(terms, page, include_deleted, tz_offset))?;
        let full = l.order.len() >= crate::searchq::PER_PAGE as usize;
        Ok((newest_first(l), full))
    }

    /// Pin (`true`) or unpin one post. The server decides who may; a refusal carries its reason.
    pub fn pin_post(&self, post: &str, pin: bool) -> R<()> {
        self.call("POST", &format!("/posts/{}/{}", safe_id(post)?, if pin { "pin" } else { "unpin" }), Some(json!({})))?;
        Ok(())
    }

    /// The pinned posts of a channel, newest first, at most `LIST_MAX`.
    pub fn pinned_posts(&self, channel: &str) -> R<Vec<Post>> {
        let l: PostList = self.get(&format!("/channels/{}/pinned", safe_id(channel)?))?;
        Ok(newest_of(l, LIST_MAX))
    }

    /// The ids of the posts I have saved (flagged), from my preferences; unusable ids are dropped and the list is capped at `FLAGS_MAX`.
    pub fn flagged_ids(&self) -> R<Vec<String>> {
        let prefs = self.preferences_of("flagged_post")?;
        Ok(prefs.iter().filter(|p| p["value"] == "true").filter_map(|p| p["name"].as_str()).filter(|n| safe_id(n).is_ok()).take(FLAGS_MAX).map(String::from).collect())
    }

    /// My preferences of one category; the server answers 404 when there are none.
    fn preferences_of(&self, category: &str) -> R<Vec<Value>> {
        match self.get(&format!("/users/me/preferences/{category}")) {
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => Ok(vec![]),
            r => r,
        }
    }

    /// The ids of my favorite channels (`favorite_channel` preferences); unusable ids are dropped, capped at `FLAGS_MAX`.
    pub fn favorite_ids(&self) -> R<Vec<String>> {
        let prefs = self.preferences_of("favorite_channel")?;
        Ok(prefs.iter().filter(|p| p["value"] == "true").filter_map(|p| p["name"].as_str()).filter(|n| safe_id(n).is_ok()).take(FLAGS_MAX).map(String::from).collect())
    }

    /// Make a channel a favorite (`true`) or not: a `favorite_channel` preference, set or deleted.
    pub fn set_favorite(&self, me: &str, channel: &str, on: bool) -> R<()> {
        let body = favorite_body(me, channel)?;
        self.call(if on { "PUT" } else { "POST" }, &format!("/users/me/preferences{}", if on { "" } else { "/delete" }), Some(body))?;
        Ok(())
    }

    /// A request on my sidebar categories (`categories::CatOp::request` and `list_request` build the path and body; ids are checked there).
    pub fn category_request(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        self.call(method, path, body)
    }

    /// Mute (`true`) or unmute a channel for me.
    pub fn set_muted(&self, channel: &str, muted: bool) -> R<()> {
        self.call("PUT", &format!("/channels/{}/members/me/notify_props", safe_id(channel)?), Some(mute_props(muted)))?;
        Ok(())
    }

    /// Save my notification settings for a channel (the server merges them into the other props).
    pub fn set_notify_props(&self, channel: &str, body: &Value) -> R<()> {
        self.call("PUT", &format!("/channels/{}/members/me/notify_props", safe_id(channel)?), Some(body.clone()))?;
        Ok(())
    }

    /// My settings for one channel.
    pub fn my_notify_props(&self, channel: &str) -> R<crate::notify::ChannelProps> {
        let m: Member = self.get(&format!("/channels/{}/members/me", safe_id(channel)?))?;
        Ok(crate::notify::ChannelProps::from_map(m.notify_props.as_ref()))
    }

    /// My recently used emoji (most used first is decided by the caller): the `recent_emojis` preference, see `recent.rs`.
    pub fn recent_emojis(&self) -> R<Vec<(String, u32)>> {
        let prefs = self.preferences_of("recent_emojis")?;
        Ok(prefs.iter().filter_map(|p| p["value"].as_str()).map(crate::recent::from_json).find(|l| !l.is_empty()).unwrap_or_default())
    }

    pub fn save_recent_emojis(&self, me: &str, json: &str) -> R<()> {
        self.call("PUT", "/users/me/preferences", Some(json!([{"user_id": safe_id(me)?, "category": "recent_emojis", "name": me, "value": json}])))?;
        Ok(())
    }

    /// Save (`true`) or unsave one post for me: a `flagged_post` preference, set or deleted.
    pub fn set_flag(&self, me: &str, post: &str, on: bool) -> R<()> {
        let body = flag_body(me, post)?;
        self.call(if on { "PUT" } else { "POST" }, &format!("/users/me/preferences{}", if on { "" } else { "/delete" }), Some(body))?;
        Ok(())
    }

    /// One page (0 is the first) of my saved posts, newest first, at most 50, in this team's channels and my direct messages.
    pub fn flagged_posts(&self, team: &str, page: u32) -> R<Vec<Post>> {
        let l: PostList = self.get(&format!("/users/me/posts/flagged?per_page=50&page={page}&team_id={}", safe_id(team)?))?;
        Ok(newest_of(l, 50))
    }

    /// One page of the threads I follow, as the server sent it (`threads.rs` reads it leniently).
    pub fn threads_page(&self, team: &str, before: &str, unread: bool) -> R<Value> {
        self.call("GET", &threads_url(team, before, unread)?, None)
    }

    /// Whether I follow one thread: the server's raw answer (a 404 means not following).
    pub fn thread_info(&self, team: &str, thread: &str) -> R<Value> {
        self.call("GET", &thread_path(team, thread, "")?, None)
    }

    /// Follow (`true`) or unfollow a thread.
    pub fn thread_follow(&self, team: &str, thread: &str, on: bool) -> R<()> {
        self.call(if on { "PUT" } else { "DELETE" }, &thread_path(team, thread, "/following")?, if on { Some(json!({})) } else { None })?;
        Ok(())
    }

    /// Mark one thread read up to `at` (milliseconds).
    pub fn thread_read(&self, team: &str, thread: &str, at: i64) -> R<()> {
        self.call("PUT", &thread_path(team, thread, &format!("/read/{}", at.max(0)))?, Some(json!({})))?;
        Ok(())
    }

    /// Mark `post` and the replies after it unread in its thread.
    pub fn thread_unread(&self, team: &str, thread: &str, post: &str) -> R<()> {
        self.call("POST", &thread_path(team, thread, &format!("/set_unread/{}", safe_id(post)?))?, Some(json!({})))?;
        Ok(())
    }

    /// Mark every thread of the team read.
    pub fn threads_read_all(&self, team: &str) -> R<()> {
        self.call("PUT", &format!("/users/me/teams/{}/threads/read", safe_id(team)?), Some(json!({})))?;
        Ok(())
    }

    /// A few people whose names start with `term` (for `from:` suggestions).
    pub fn suggest_users(&self, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term, "limit": 20}))
    }

    pub fn search_users(&self, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term}))
    }

    /// People for the Direct Messages window: active accounts of `team` matching `term`, at most 50. The server cuts the list off before
    /// the app sees it, so deactivated ones asked for as well would push active ones out: `dm.rs` adds those I have a conversation with.
    pub fn search_people(&self, team: &str, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term, "team_id": safe_id(team)?, "limit": 50}))
    }

    /// Opens (creating if needed) my direct channel with `other`.
    pub fn direct(&self, other: &str) -> R<Channel> {
        self.channel_of(self.post("/channels/direct", json!([self.me()?.id, other]))?)
    }

    pub fn me(&self) -> R<Me> {
        self.get_within("/users/me", SIGN_IN_SECS)
    }

    /// A GET or POST answered as raw JSON, for the Admin console (which reads only the fields it needs and skips the rest).
    pub fn get_value(&self, path: &str) -> R<Value> {
        self.call("GET", path, None)
    }

    /// The `roles` of `/users/me` or of my team membership, asked once per sign-in (a failure is not kept).
    /// shortcut: a role changed meanwhile shows after the next start or sign-in (it only decides which menu items are drawn; the server
    /// still decides); drop the entry on `user_role_updated` / `memberrole_updated` if that matters.
    pub fn roles_kept(&self, path: &str) -> R<Value> {
        if let Some(v) = lock(&self.kept).get(path) {
            return Ok(v.clone());
        }
        let v = json!({"roles": self.get_value(path)?["roles"]});
        lock(&self.kept).insert(path.to_string(), v.clone());
        Ok(v)
    }

    /// Like `get_value`, but a body that is not JSON is an error instead of `null`: for answers where `null` means something.
    pub fn get_json(&self, path: &str) -> R<Value> {
        self.get(path)
    }

    pub fn post_value(&self, path: &str, body: Value) -> R<Value> {
        self.call("POST", path, Some(body))
    }

    /// Any GET, POST, PUT or DELETE answered as raw JSON (the team dialogs, `teamdlg.rs`, build their own checked paths).
    pub fn raw(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        self.call(method, path, body)
    }

    pub fn teams(&self) -> R<Vec<Team>> {
        let mut teams: Vec<Team> = self.get_within("/users/me/teams", SIGN_IN_SECS)?;
        teams.truncate(MAX_TEAMS); // a hostile server cannot make us fetch thousands of icons
        Ok(teams)
    }

    /// Whether the server refuses everything (but `/users/me`) because it requires multi-factor authentication and my account has none
    /// (`MFARequired` in its `app/authentication.go`, a 403). Asks for the teams again, because that error had no words.
    pub fn wants_mfa(&self) -> bool {
        self.request("GET", "/users/me/teams", None, Duration::from_secs(SIGN_IN_SECS)).is_err_and(|e| matches!(e.downcast_ref(), Some(Refusal { id, .. }) if id == "api.context.mfa_required.app_error"))
    }

    /// My `teams_order` preference (comma-separated ids; "" when unset). Read only.
    pub fn teams_order(&self) -> R<String> {
        Ok(crate::teams::order_value(&Value::Array(self.preferences_of("teams_order")?)))
    }

    /// Unread and mention counts of every team I am in (the server's raw list, read by `teams.rs`).
    pub fn team_unread(&self) -> R<Value> {
        self.call("GET", "/users/me/teams/unread?include_collapsed_threads=true", None)
    }

    /// `team_unread` with direct and group messages too: they have no team, and the server leaves out only the team named in
    /// `exclude_team` (unnamed: the empty one, theirs).
    /// An answer that is no list (a hotel's sign-in page) is an error, not "nothing unread".
    pub fn server_unread(&self, crt: bool) -> R<Vec<Value>> {
        self.get(&format!("/users/me/teams/unread?exclude_team=none&include_collapsed_threads={crt}"))
    }

    /// The pages of `GET /teams` (the teams I could join), at most `MAX_TEAMS` teams.
    pub fn teams_pages(&self) -> R<Vec<Value>> {
        let mut pages = Vec::new();
        for page in 0..(crate::teams::MAX_TEAMS / crate::teams::PAGE_SIZE) as u32 {
            let v = self.call("GET", &crate::teams::list_path(page), None)?;
            let full = v.as_array().is_some_and(|a| a.len() >= crate::teams::PAGE_SIZE);
            pages.push(v);
            if !full {
                break;
            }
        }
        Ok(pages)
    }

    pub fn join_team(&self, team: &str, user: &str) -> R<()> {
        self.call("POST", &format!("/teams/{}/members", safe_id(team)?), Some(crate::teams::join_body(team, user)?))?;
        Ok(())
    }

    /// Join the team an invite is for (already a member: the server answers with my membership all the same); the team's id.
    pub fn join_invite(&self, code: &crate::teams::InviteCode) -> R<String> {
        let m = self.call("POST", &crate::teams::invite_path(code), None)?;
        Ok(safe_id(m["team_id"].as_str().unwrap_or(""))?.to_string())
    }

    pub fn leave_team(&self, team: &str, user: &str) -> R<()> {
        self.call("DELETE", &crate::teams::member_path(team, user)?, None)?;
        Ok(())
    }

    pub fn channels(&self, team: &str) -> R<Vec<Channel>> {
        self.get_rooted(&format!("/users/me/teams/{}/channels", safe_id(team)?))
    }

    pub fn posts(&self, channel: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}{}", safe_id(channel)?, self.roots_only()))
    }

    /// The posts of a channel, replies too, deleted after `since`: (id, its thread's root or "").
    /// shortcut: the server answers with at most 1000 changed posts, so after more changes than that some deletes are missed until the
    /// channel is reopened; so are posts erased from its database, which no answer lists.
    pub fn deleted_since(&self, channel: &str, since: i64) -> R<Vec<(String, String)>> {
        Ok(deleted_in(&self.get(&format!("/channels/{}/posts?since={since}", safe_id(channel)?))?))
    }

    /// The posts of these ids that I may read (at most 1,000).
    pub fn posts_by_ids(&self, ids: &[String]) -> R<Vec<Post>> {
        Ok(serde_json::from_value(self.post("/posts/ids", serde_json::json!(ids))?)?)
    }

    /// One post by id (the server refuses with its own reason when I may not read its channel).
    pub fn post_by_id(&self, id: &str) -> R<Post> {
        Ok(serde_json::from_value(self.call("GET", &format!("/posts/{}", safe_id(id)?), None)?)?)
    }

    /// Where a link points: a message's channel and team (`/posts/{id}/info`, which also answers for channels I have not joined),
    /// a channel of `team` by its name, or a person by username.
    pub fn locate(&self, team: &str, link: &crate::permalink::Link) -> R<crate::permalink::Place> {
        use crate::permalink::{Link, Place};
        match link {
            Link::Post(id) => {
                let info = self.call("GET", &format!("/posts/{}/info", safe_id(id)?), None).or_else(|e| {
                    // an old server without that address: a message I may read says its channel, and the channel its team
                    let channel = self.post_by_id(id).map_err(|_| e)?.channel_id;
                    let c = self.call("GET", &format!("/channels/{}", safe_id(&channel)?), None)?;
                    R::Ok(json!({"team_id": c["team_id"], "channel_id": c["id"], "channel_type": c["type"], "channel_display_name": c["display_name"], "has_joined_team": true, "has_joined_channel": c["type"] != "O"}))
                })?;
                Place::from_info(&info).ok_or_else(|| "unexpected answer".into())
            }
            Link::Person(name) => {
                if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) || name.starts_with('.') {
                    return Err("not a username".into());
                }
                let u = self.call("GET", &format!("/users/username/{name}"), None)?;
                Ok(Place { team: String::new(), channel: safe_id(u["id"].as_str().unwrap_or(""))?.into(), name: String::new(), open: false, in_team: true, in_channel: false })
            }
            Link::Channel { name, .. } => {
                let team = safe_id(team)?;
                let c: Channel = serde_json::from_value(self.call("GET", &format!("/teams/{team}/channels/name/{}", safe_id(name)?), None)?)?;
                safe_id(&c.id)?;
                // only asked for a channel that is not in my list; the server shows a direct or group message only to its members
                let direct = matches!(c.kind.as_str(), "D" | "G");
                Ok(Place { team: if direct { String::new() } else { team.into() }, channel: c.id, name: crate::clean_to(&c.display_name, 64), open: c.kind == "O", in_team: true, in_channel: direct })
            }
        }
    }

    /// The page of posts just before the post with id `before`.
    pub fn posts_before(&self, channel: &str, before: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}&before={}{}", safe_id(channel)?, safe_id(before)?, self.roots_only()))
    }

    /// The page of posts just after the post with id `after`.
    pub fn posts_after(&self, channel: &str, after: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}&after={}{}", safe_id(channel)?, safe_id(after)?, self.roots_only()))
    }

    /// The post `id` with the page before it and the page after it, and whether there are older ones. The server compares times: asked for
    /// what follows the last post before it, it answers with the post itself and all that share its millisecond.
    pub fn posts_around(&self, channel: &str, id: &str) -> R<(Vec<Post>, bool)> {
        let mut posts = self.posts_before(channel, id)?;
        let more = !posts.is_empty(); // (a short page is not the beginning: an old server hides burn-on-read messages after counting)
        let from = match posts.last().map(|p| p.id.clone()) {
            Some(last) => last,
            None => {
                posts.push(self.post_by_id(id)?); // the channel's first message
                id.to_string()
            }
        };
        posts.extend(self.posts_after(channel, &from)?);
        Ok((posts, more))
    }

    /// With collapsed reply threads a page of a channel is root posts only (their `reply_count` comes with them).
    fn roots_only(&self) -> &'static str {
        if self.crt() { "&collapsedThreads=true" } else { "" }
    }

    fn fetch_posts(&self, path: &str) -> R<Vec<Post>> {
        oldest_first(&self.fetch(path, USUAL)?.body_mut().read_to_string()?)
    }

    /// `root` is the thread's root post id, or "" for a new top-level post. `file_ids` are files already uploaded to this channel.
    /// `pending_id` is `{my id}:{when it was first tried, ms}:{n}`. When an answer is lost, the message may have arrived: the channel is asked
    /// first, and only then is it sent again, under the same id, for which the server makes one post in 30 s (`deduplicateCreatePost`). A
    /// later retry by the user starts with the question too. Without an answer to it nothing is sent, nor once `ended` says that the user
    /// signed out.
    /// shortcut: servers in a cluster do not share the ids they remember, so one that is still working on the first try when another gets the
    /// second makes two posts; only the server could prevent that.
    #[allow(clippy::too_many_arguments)]
    pub fn send_unless(&self, ended: &dyn Fn() -> bool, channel: &str, root: &str, message: &str, file_ids: &[String], opts: &crate::priority::SendOpts, pending_id: &str) -> R<Post> {
        let mut body = json!({"channel_id": channel, "root_id": root, "message": message, "file_ids": file_ids, "pending_post_id": pending_id});
        opts.add_to(&mut body);
        let tried = pending_id.split(':').nth(1).and_then(|ms| ms.parse::<i64>().ok());
        let mut look = tried.is_some_and(|t| jiff::Timestamp::now().as_millisecond() - t > SEND_LATE_MS);
        let end = Instant::now() + SEND_WINDOW;
        let left = || end.saturating_duration_since(Instant::now());
        let (mut wait, mut lost) = (Duration::from_secs(1), false);
        loop {
            let there = if let (true, Some(t)) = (look, tried) { self.arrived(&body, t, &left) } else { Ok(None) };
            let post = || if ended() { Err("signed out".into()) } else { self.send_once(&body, left().min(SEND_TRY)) };
            let e = match there.and_then(|p| p.map_or_else(post, Ok)) {
                Ok(p) => {
                    lock(&self.sent).insert(p.id.clone());
                    return Ok(p);
                }
                Err(e) => e,
            };
            lost |= answer_lost(e.as_ref(), lost);
            if tried.is_none() || !answer_lost(e.as_ref(), lost) || left() <= wait || !pause(wait, ended) {
                return Err(e);
            }
            (wait, look) = (wait * 2, true);
        }
    }

    #[cfg(test)]
    pub fn send(&self, channel: &str, root: &str, message: &str, file_ids: &[String], opts: &crate::priority::SendOpts, pending_id: &str) -> R<Post> {
        self.send_unless(&|| false, channel, root, message, file_ids, opts, pending_id)
    }

    fn send_once(&self, body: &Value, limit: Duration) -> R<Post> {
        Ok(self.request("POST", "/posts", Some(body.clone()), limit)?.body_mut().read_json()?)
    }

    /// The post an earlier try of this message (first made at `tried`, by this computer's clock) left on the server. The server does not keep
    /// pending ids, so it is one of mine from then on with the same text, files and thread that no other send was answered with.
    /// shortcut: not found when a plugin changed the text, or among more than 1000 posts changed since (the server's limit).
    fn arrived(&self, body: &Value, tried: i64, left: &dyn Fn() -> Duration) -> R<Option<Post>> {
        let ping = self.fetch("/system/ping", left().min(SEND_LOOK))?;
        // `tried` by the server's clock, which stamps the posts
        let now = clock(&ping);
        let since = (now.map_or(tried, |n| n - (jiff::Timestamp::now().as_millisecond() - tried)) - SEND_SLACK_MS).max(1);
        let channel = safe_id(body["channel_id"].as_str().unwrap_or_default())?;
        let mut v: Value = self.fetch(&format!("/channels/{channel}/posts?since={}", since - 1), left().min(SEND_LOOK))?.body_mut().read_json()?;
        let me = body["pending_post_id"].as_str().and_then(|p| p.split(':').next()).unwrap_or_default();
        let sent = lock(&self.sent);
        let files = |p: &Value| p["file_ids"].as_array().cloned().unwrap_or_default();
        let text = |p: &Value| unproxied(p["message"].as_str().unwrap_or_default().trim());
        let same = |p: &&mut Value| {
            p["user_id"] == me && p["create_at"].as_i64().is_some_and(|at| at >= since) && p["original_id"].as_str().unwrap_or_default().is_empty()
                && p["root_id"].as_str().unwrap_or_default() == body["root_id"] && text(p) == text(body) && files(p) == files(body)
                && !p["id"].as_str().is_some_and(|id| sent.contains(id))
        };
        let found = v["posts"].as_object_mut().into_iter().flat_map(|m| m.values_mut()).find(same).map(Value::take);
        let mut found: Option<Post> = found.map(serde_json::from_value).transpose()?;
        if let Some(p) = &mut found {
            p.pending_post_id = body["pending_post_id"].as_str().unwrap_or_default().into(); // it is known as mine by that
        }
        Ok(found)
    }

    /// What the server offers: message priority, acknowledgements, persistent notifications and burn-on-read (all off when unreadable).
    pub fn caps(&self) -> crate::priority::Caps {
        let Ok(v) = self.get::<Value>("/config/client?format=old") else { return Default::default() };
        let mut caps = crate::priority::Caps::parse(&v);
        let server = v["CollapsedThreads"].as_str().unwrap_or("");
        caps.crt = self.crt_for(server).unwrap_or_else(|_| crate::threads::crt_on(server, None));
        caps.crt_default = server.starts_with("default_").then(|| server == "default_on");
        caps
    }

    /// Whether burn-on-read is offered now, and its seconds (`None` when unreadable).
    pub fn burn_offered(&self) -> Option<(bool, u32)> {
        let caps = crate::priority::Caps::parse(&self.get::<Value>("/config/client?format=old").ok()?);
        Some((caps.burn, caps.burn_secs))
    }

    /// Whether collapsed reply threads are on for me, for the server's `CollapsedThreads` setting.
    fn crt_for(&self, server: &str) -> R<bool> {
        // my own choice only matters where the server leaves it to me. The whole category is read: one preference that is unset is a 400,
        // the same as a database that fails; a category with nothing in it is a 404
        let mine: Vec<Value> = if server.starts_with("default_") {
            match self.get("/users/me/preferences/display_settings") {
                Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => vec![],
                r => r?,
            }
        } else {
            vec![]
        };
        Ok(crate::threads::crt_on(server, mine.iter().find(|p| p["name"] == "collapsed_reply_threads").and_then(|p| p["value"].as_str())))
    }

    /// `caps().crt`, but not being able to tell is an error.
    pub fn my_crt(&self) -> R<bool> {
        self.crt_for(self.get::<Value>("/config/client?format=old")?["CollapsedThreads"].as_str().unwrap_or(""))
    }

    /// My presence ("dnd", ...; "" when the server has statuses switched off, a 404) and when Do Not Disturb ends (unix seconds). Unlike
    /// `statuses`, a failure is an error.
    pub fn my_status(&self, me: &str) -> R<(String, Option<i64>)> {
        let v: Value = match self.get(&format!("/users/{}/status", safe_id(me)?)) {
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => return Ok(Default::default()),
            r => r?,
        };
        Ok((v["status"].as_str().ok_or("no status in the answer")?.to_string(), v["dnd_end_time"].as_i64()))
    }

    /// Whether Mattermost itself says that my session is over; None when it could not be asked. Asked of my status and not of `/users/me`,
    /// which counts as activity: an unattended app would never reach the server's idle timeout. Statuses switched off is a 404.
    pub fn session_refused(&self) -> Option<bool> {
        let ask = || -> R<bool> {
            let mut r = self.agent.get(format!("{}/api/v4/users/me/status", self.base)).config().http_status_as_error(false).timeout_global(Some(Duration::from_secs(5))).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
            Ok(own_401(&r) && r.body_mut().read_json::<Value>().unwrap_or_default()["id"] == "api.context.session_expired.app_error")
        };
        ask().ok()
    }

    /// My drafts in a team (and in direct and group messages). Entries that do not check out are left out.
    pub fn drafts(&self, team: &str) -> R<Vec<ServerDraft>> {
        let v: Value = self.get(&format!("/users/me/teams/{}/drafts", safe_id(team)?))?; // `null` when there are none
        Ok(v.as_array().into_iter().flatten().take(crate::draftsync::MAX_LIST).filter_map(ServerDraft::parse).collect())
    }

    /// Write one draft, or (`None`) delete it. Returns the server's time of the stored version (0: none given).
    pub fn save_draft(&self, channel: &str, root: &str, draft: Option<&Remote>) -> R<i64> {
        let (channel, conn) = (safe_id(channel)?, self.conn.lock().map(|c| c.clone()).unwrap_or_default());
        let auth = format!("Bearer {}", self.token);
        let r = match draft {
            Some(d) => {
                let mut body = json!({"channel_id": channel, "root_id": root, "message": d.text, "file_ids": d.files});
                if d.prio.is_set() {
                    let mut meta = json!({});
                    crate::priority::SendOpts { prio: d.prio, ..Default::default() }.add_to(&mut meta);
                    body["priority"] = meta["metadata"]["priority"].take();
                }
                self.agent.post(format!("{}/api/v4/drafts", self.base)).config().http_status_as_error(false).build().header("Authorization", auth).header("Connection-Id", conn).send_json(body)?
            }
            None => {
                let thread = if root.is_empty() { String::new() } else { format!("/{}", safe_id(root)?) };
                self.agent.delete(format!("{}/api/v4/users/me/channels/{channel}/drafts{thread}", self.base)).config().http_status_as_error(false).build().header("Authorization", auth).header("Connection-Id", conn).call()?
            }
        };
        // (it is stored whatever the answer's body says)
        let v: Value = Self::explain(r)?.body_mut().read_json().unwrap_or_default();
        Ok(crate::priority::clamp_ms(v["update_at"].as_i64().unwrap_or(0)))
    }

    /// Acknowledge (or take back the acknowledgement of) a post.
    pub fn ack(&self, me: &str, post: &str, add: bool) -> R<()> {
        let path = format!("/users/{}/posts/{}/ack", safe_id(me)?, safe_id(post)?);
        self.call(if add { "POST" } else { "DELETE" }, &path, add.then(|| json!({}))).map(drop)
    }

    /// My scheduled messages of a team and of direct and group messages.
    pub fn scheduled(&self, team: &str) -> R<Value> {
        listing(self.call("GET", &format!("/posts/scheduled/team/{}?includeDirectChannels=true", safe_id(team)?), None)?)
    }

    /// Returns what the server says it stored.
    pub fn schedule(&self, body: Value) -> R<Value> {
        self.call("POST", "/posts/schedule", Some(body))
    }

    /// The same.
    pub fn reschedule(&self, id: &str, body: Value) -> R<Value> {
        self.call("PUT", &format!("/posts/schedule/{}", safe_id(id)?), Some(body))
    }

    pub fn unschedule(&self, id: &str) -> R<()> {
        self.call("DELETE", &format!("/posts/schedule/{}", safe_id(id)?), None).map(drop)
    }

    /// `POST /posts` with a ready body; returns the post as the server made it.
    pub fn post_raw(&self, body: Value) -> R<Value> {
        self.call("POST", "/posts", Some(body))
    }

    /// Ask the server to remind `me` of a post at `at` (unix seconds).
    pub fn remind(&self, me: &str, post: &str, at: i64) -> R<()> {
        let path = format!("/users/{}/posts/{}/reminder", safe_id(me)?, safe_id(post)?);
        self.call("POST", &path, Some(json!({"target_time": at}))).map(drop)
    }

    /// Open a burn-on-read post: the post (with its text and `expire_at`) and the server's own clock from the answer's `Date` header
    /// (milliseconds), so the time left never depends on this computer's clock.
    pub fn reveal(&self, post: &str) -> R<(Post, Option<i64>)> {
        let mut r = self.request("GET", &format!("/posts/{}/reveal", safe_id(post)?), None, USUAL)?;
        let now = clock(&r);
        Ok((r.body_mut().read_json()?, now))
    }

    /// Burn a post now (a reader: it expires for me; the author: it is deleted for everyone).
    pub fn burn(&self, post: &str) -> R<()> {
        self.call("DELETE", &format!("/posts/{}/burn", safe_id(post)?), None).map(drop)
    }

    /// The root post and its replies, oldest first, read `THREAD_PAGE` at a time (see `page_thread`).
    pub fn thread(&self, root: &str, cap: usize) -> R<ThreadFetch> {
        page_thread(cap, THREAD_MAX_PAGES, |from| self.thread_page(root, from))
    }

    /// One page of a thread, after the post `from` (id and time).
    pub fn thread_page(&self, root: &str, from: Option<(&str, i64)>) -> R<Vec<Post>> {
        let mut path = format!("/posts/{}/thread?perPage={THREAD_PAGE}&direction=down", safe_id(root)?);
        if let Some((id, at)) = from {
            path += &format!("&fromPost={}&fromCreateAt={at}", safe_id(id)?);
        }
        self.fetch_posts(&path)
    }

    /// `get_value` for an answer that may be larger than ureq's 10 MB default; one over `max` bytes is an error that says so.
    /// With a `body` it is a POST, and the server may take a while (a search through its log stops after 20 s on each node).
    pub fn large(&self, path: &str, body: Option<Value>, max: u64) -> R<Value> {
        let method = if body.is_some() { "POST" } else { "GET" };
        self.request(method, path, body, Duration::from_secs(60))?.body_mut().with_config().limit(max).read_json().map_err(|e| format!("could not read the answer (the most read is {} MB): {e}", max >> 20).into())
    }

    /// Stream an admin download (`/logs/download`, `/system/support_packet`) into `w`, at most `max` bytes, with the server's reason on refusal.
    pub fn download_admin(&self, path: &str, max: u64, w: &mut impl std::io::Write) -> R<u64> {
        // the server builds a support packet before it answers: give it time
        let mut r = self.request("GET", path, None, Duration::from_secs(900))?;
        Ok(std::io::copy(&mut r.body_mut().with_config().limit(max).reader(), w)?)
    }

    /// One page of the files of a channel (newest first), from the team's file search.
    /// With `words`, only the files whose name (or text) has them.
    pub fn channel_files(&self, team: &str, channel: &str, channel_name: &str, page: u32, words: &str) -> R<crate::files::Page> {
        let v: Value = self.post(&format!("/teams/{}/files/search", safe_id(team)?), crate::files::search_body(safe_id(channel)?, channel_name, page, words))?;
        Ok(crate::files::parse_page(&v, channel))
    }

    /// Turn a non-2xx answer into an error carrying the server's own explanation ("edit time limit exceeded", "no permission"...).
    fn explain(mut r: ureq::http::Response<ureq::Body>) -> R<ureq::http::Response<ureq::Body>> {
        if r.status().is_success() {
            return Ok(r);
        }
        if r.status().as_u16() == 429 {
            return Err(RateLimited(retry_after(r.headers())).into()); // the body is just "limit exceeded"
        }
        let v: Value = r.body_mut().read_json().unwrap_or_default();
        let text = crate::clean_to(&format!("{}: {}", r.status(), v["message"].as_str().unwrap_or("the server refused the request")), ERR_MAX); // the server's words: one clean line
        Err(Refusal { id: crate::clean_to(v["id"].as_str().unwrap_or(""), 200), text }.into())
    }

    /// Change the text of one of my posts.
    pub fn edit_post(&self, id: &str, message: &str) -> R<Post> {
        Ok(self.request("PUT", &format!("/posts/{}/patch", safe_id(id)?), Some(json!({"message": message})), USUAL)?.body_mut().read_json()?)
    }

    pub fn delete_post(&self, id: &str) -> R<()> {
        self.call("DELETE", &format!("/posts/{}", safe_id(id)?), None).map(drop)
    }

    /// Add my reaction `emoji` to a post.
    pub fn add_reaction(&self, user: &str, post: &str, emoji: &str) -> R<()> {
        if !valid_emoji_name(emoji) {
            return Err(format!("unsupported emoji name {emoji:?}").into());
        }
        self.call("POST", "/reactions", Some(json!({"user_id": safe_id(user)?, "post_id": safe_id(post)?, "emoji_name": emoji}))).map(drop)
    }

    pub fn remove_reaction(&self, user: &str, post: &str, emoji: &str) -> R<()> {
        self.call("DELETE", &reaction_path(user, post, emoji)?, None).map(drop)
    }

    /// Send a request that has (`Some`) or has no JSON body and return the JSON answer (`null` when it is none); a refusal carries the
    /// server's own reason.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        Ok(self.request(method, path, body, USUAL)?.body_mut().read_json().unwrap_or_default())
    }

    /// `call` with its own time limit, and the answer as it came.
    fn request(&self, method: &str, path: &str, body: Option<Value>, limit: Duration) -> R<ureq::http::Response<ureq::Body>> {
        let (url, auth, limit) = (format!("{}/api/v4{path}", self.base), format!("Bearer {}", self.token), Some(limit));
        let a = &self.agent;
        Self::explain(match verb(method) {
            "POST" => a.post(url).config().http_status_as_error(false).timeout_global(limit).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "PUT" => a.put(url).config().http_status_as_error(false).timeout_global(limit).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "PATCH" => a.patch(url).config().http_status_as_error(false).timeout_global(limit).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "DELETE" => a.delete(url).config().http_status_as_error(false).timeout_global(limit).build().header("Authorization", auth).call()?,
            _ => a.get(url).config().http_status_as_error(false).timeout_global(limit).build().header("Authorization", auth).call()?,
        })
    }

    /// One page (`BROWSE_PAGE` channels, by display name, from page 0) of the public channels of a team, joined or not; or, for a
    /// non-empty `term`, the server's search (it has no paging: the caller caps what it keeps).
    pub fn browse_channels(&self, team: &str, term: &str, page: u32) -> R<Vec<Channel>> {
        let team = safe_id(team)?;
        let v = if term.is_empty() { self.call("GET", &format!("/teams/{team}/channels?page={page}&per_page={BROWSE_PAGE}"), None)? } else { self.call("POST", &format!("/teams/{team}/channels/search"), Some(json!({"term": term})))? };
        Ok(serde_json::from_value(v)?)
    }

    /// Member counts of many channels in one request (`POST /channels/stats/member_count`).
    pub fn channel_counts(&self, ids: &[String]) -> R<Vec<(String, i64)>> {
        let ids = ids.iter().map(|i| safe_id(i)).collect::<R<Vec<_>>>()?;
        let v = self.call("POST", "/channels/stats/member_count", Some(json!(ids)))?;
        Ok(v.as_object().into_iter().flatten().filter_map(|(k, n)| Some((k.clone(), n.as_i64()?.clamp(0, 1_000_000)))).collect())
    }

    pub fn join_channel(&self, channel: &str) -> R<Channel> {
        let channel = safe_id(channel)?;
        let me = self.me()?;
        self.call("POST", &format!("/channels/{channel}/members"), Some(json!({"user_id": safe_id(&me.id)?})))?;
        self.channel(channel)
    }

    pub fn create_channel(&self, team: &str, name: &str, display_name: &str, purpose: &str, private: bool) -> R<Channel> {
        let body = json!({"team_id": safe_id(team)?, "name": name, "display_name": display_name, "purpose": purpose, "type": if private { "P" } else { "O" }});
        self.channel_of(self.call("POST", "/channels", Some(body))?)
    }

    pub fn leave_channel(&self, channel: &str) -> R<()> {
        let me = self.me()?;
        self.call("DELETE", &format!("/channels/{}/members/{}", safe_id(channel)?, safe_id(&me.id)?), None)?;
        Ok(())
    }

    /// Archive (the server's "delete") a channel for everyone.
    pub fn archive_channel(&self, channel: &str) -> R<()> {
        self.call("DELETE", &format!("/channels/{}", safe_id(channel)?), None)?;
        Ok(())
    }

    /// Open (creating if needed) a group message with 2 to 7 other people.
    pub fn group_channel(&self, others: &[String]) -> R<Channel> {
        let me = self.me()?.id;
        let mut ids: Vec<&str> = vec![safe_id(&me)?];
        for o in others {
            if !ids.contains(&safe_id(o)?) {
                ids.push(o);
            }
        }
        if !(3..=8).contains(&ids.len()) {
            return Err("A group message needs 2 to 7 other people.".into());
        }
        self.channel_of(self.call("POST", "/channels/group", Some(json!(ids)))?)
    }

    /// All my preferences (the list also holds saved posts and favorites); the caller keeps only what it knows.
    pub fn preferences(&self) -> R<Vec<Value>> {
        self.get("/users/me/preferences")
    }

    /// Write some of my preferences of one category (`items` are (name, value)).
    pub fn put_preferences(&self, me: &str, cat: &str, items: &[(&str, &str)]) -> R<()> {
        let me = safe_id(me)?;
        let body: Vec<Value> = items.iter().map(|(n, v)| json!({"user_id": me, "category": cat, "name": n, "value": v})).collect();
        self.call("PUT", "/users/me/preferences", Some(Value::Array(body)))?;
        Ok(())
    }

    /// When they were last active (milliseconds; 0 when the server does not say, or when they chose not to show it: the server tells it
    /// all the same and leaves it to the app).
    pub fn last_activity(&self, id: &str) -> R<i64> {
        let id = safe_id(id)?;
        if !shows_last_active(&self.get_value(&format!("/users/{id}"))?) {
            return Ok(0);
        }
        Ok(self.call("GET", &format!("/users/{id}/status"), None)?["last_activity_at"].as_i64().unwrap_or(0))
    }

    /// One user's full profile (what the server's privacy settings allow me to see).
    pub fn user(&self, id: &str) -> R<Me> {
        Ok(serde_json::from_value(self.call("GET", &format!("/users/{}", safe_id(id)?), None)?)?)
    }

    /// Change my own profile text (`body` has only the fields to change); the server answers with the updated user or its reason.
    pub fn patch_me(&self, body: Value) -> R<Me> {
        Ok(serde_json::from_value(self.call("PUT", "/users/me/patch", Some(body))?)?)
    }

    /// One channel, as the server has it now.
    pub fn channel(&self, id: &str) -> R<Channel> {
        self.channel_of(self.call("GET", &format!("/channels/{}", safe_id(id)?), None)?)
    }

    /// One page of a channel's members (user id, channel admin, guest), and on the first page how many it has in all (else 0, or when the server does not say).
    pub fn channel_members(&self, id: &str, page: usize, per_page: usize) -> R<(Vec<ChannelRole>, i64)> {
        let id = safe_id(id)?;
        let v = self.call("GET", &format!("/channels/{id}/members?page={page}&per_page={per_page}"), None)?;
        let ids = v.as_array().into_iter().flatten().filter_map(|m| m["user_id"].as_str().map(|u| (u.to_string(), m["scheme_admin"] == true, m["scheme_guest"] == true))).collect();
        let stats = (page == 0).then(|| self.call("GET", &format!("/channels/{id}/stats"), None).ok()).flatten();
        let count = stats.and_then(|s| s["member_count"].as_i64()).unwrap_or(0);
        Ok((ids, count))
    }

    /// A channel's member count (0 when the server does not say) and the server's clock from the answer's `Date` header (milliseconds).
    pub fn member_count(&self, id: &str) -> R<(i64, Option<i64>)> {
        let mut r = self.request("GET", &format!("/channels/{}/stats", safe_id(id)?), None, USUAL)?;
        let now = clock(&r);
        let v: Value = r.body_mut().read_json()?;
        Ok((v["member_count"].as_i64().unwrap_or(0).clamp(0, 1_000_000), now))
    }

    /// Change a channel's header and/or purpose (`body` comes from `details::patch_body`).
    pub fn patch_channel(&self, id: &str, body: Value) -> R<Channel> {
        self.channel_of(self.call("PUT", &format!("/channels/{}/patch", safe_id(id)?), Some(body))?)
    }

    /// Make a channel private (`true`) or public (`false`); the server answers with the changed channel.
    pub fn convert_channel(&self, id: &str, private: bool) -> R<Channel> {
        let body = json!({"privacy": if private { "P" } else { "O" }});
        self.channel_of(self.call("PUT", &format!("/channels/{}/privacy", safe_id(id)?), Some(body))?)
    }

    /// Archived channels of a team that the server shows this user, and why some may be missing (see `all_pages`).
    pub fn archived_channels(&self, team: &str) -> R<(Vec<Channel>, Option<String>)> {
        let team = safe_id(team)?;
        all_pages(|page| self.get(&format!("/teams/{team}/channels/deleted?page={page}&per_page={BROWSE_PAGE}")))
    }

    pub fn restore_channel(&self, id: &str) -> R<Channel> {
        self.channel_of(self.call("POST", &format!("/channels/{}/restore", safe_id(id)?), None)?)
    }

    pub fn add_channel_member(&self, channel: &str, user: &str) -> R<()> {
        self.call("POST", &format!("/channels/{}/members", safe_id(channel)?), Some(json!({"user_id": safe_id(user)?})))?;
        Ok(())
    }

    pub fn remove_channel_member(&self, channel: &str, user: &str) -> R<()> {
        self.call("DELETE", &format!("/channels/{}/members/{}", safe_id(channel)?, safe_id(user)?), None)?;
        Ok(())
    }

    pub fn set_channel_admin(&self, channel: &str, user: &str, admin: bool) -> R<()> {
        let path = format!("/channels/{}/members/{}/schemeRoles", safe_id(channel)?, safe_id(user)?);
        self.call("PUT", &path, Some(json!({"scheme_admin": admin, "scheme_user": true})))?;
        Ok(())
    }

    /// The teams every member of a group message belongs to (where it can become a channel). Guests are refused (403).
    pub fn common_teams(&self, channel: &str) -> R<Value> {
        // not `call`: it takes an unreadable answer for an empty one, which would say that no team has everyone in it
        Ok(self.request("GET", &format!("/channels/{}/common_teams", safe_id(channel)?), None, USUAL)?.body_mut().read_json()?)
    }

    /// Turn a group message into a private channel of `team`.
    pub fn convert_group(&self, id: &str, team: &str, name: &str, display: &str) -> R<Channel> {
        let id = safe_id(id)?;
        let body = json!({"channel_id": id, "team_id": safe_id(team)?, "name": name, "display_name": display});
        self.channel_of(self.call("POST", &format!("/channels/{id}/convert_to_channel"), Some(body))?)
    }

    pub fn users_by_ids(&self, ids: &[String]) -> R<Vec<Me>> {
        self.post("/users/ids", json!(ids))
    }
}

/// The people of one list of the server's `@` answer: at most 20, entries that do not parse and deactivated accounts are left out.
fn parse_people(v: &Value, key: &str) -> Vec<Me> {
    v.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|u| serde_json::from_value::<Me>(u.clone()).ok()).filter(|u| u.delete_at == 0).take(20).collect()).unwrap_or_default()
}

/// The channels of the server's `~` answer. The server only lists what I may see (public channels, and private ones I am in; see spec 057);
/// still only public and private channels that are not archived are taken, at most 20.
fn parse_completable_channels(v: &Value) -> Vec<Channel> {
    v.as_array().map(|a| a.iter().filter_map(|c| serde_json::from_value::<Channel>(c.clone()).ok()).filter(|c| matches!(c.kind.as_str(), "O" | "P") && c.delete_at == 0).take(20).collect()).unwrap_or_default()
}

/// The scheduled list is an object; anything else is a cut-off or foreign answer (`call` makes it `Null`), not "nothing scheduled".
fn listing(v: Value) -> R<Value> {
    if v.is_object() { Ok(v) } else { Err("unexpected answer".into()) }
}

#[cfg(test)]
mod tls_test;

#[cfg(test)]
pub(crate) mod tests;
