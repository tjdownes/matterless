// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! My account's security (bead mtl-9t9): password, email, username, multi-factor, where I am signed in, and personal access tokens.
//! Passwords, codes, the MFA secret and a new token live in `Secret`s (zeroed when dropped), only while their page is open, and are
//! never written anywhere. A write is sent once, never retried. The server decides what is allowed.
//! Endpoints were read in the server source (`channels/api4/user.go`, `channels/app/session.go`).
//! shortcut: egui, the request and response bodies and the clipboard make copies that are not overwritten.

use super::*;
use crate::admin::{Answer as Confirmed, Confirm, Secret};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};

/// The server's longest password (bytes), username and token description (bytes).
const PASSWORD_MAX: usize = 72;
const USERNAME_MAX: usize = 64;
const DESCRIPTION_MAX: usize = 255;
/// Rows shown at first and with each "Show more"; also the size of a page of tokens.
const ROWS: usize = 100;
/// The most kept of a list. The server ends the oldest sessions past 500 (`maxSessionsLimit`); tokens have no limit there.
const LIST_MAX: usize = 500;
/// What the server calls a program it does not know, this one included.
const UNKNOWN_APP: &str = "Unknown/0.0";
/// How the window lists it.
pub(crate) const UNKNOWN_LABEL: &str = "Unknown program (matterless is listed like this)";
/// Longest MFA secret or token taken from the server (it sends 32 and 26 characters).
const SECRET_MAX: usize = 128;
/// Largest QR picture (base64 bytes, then pixels per side) the server is believed about.
const QR_MAX: usize = 64 << 10;
const QR_EDGE: u32 = 1024;
const DAY_MS: i64 = 86_400_000;
const OWN_TOKEN: &str = "If this app signed in with it, you are signed out here.";
/// The new secret of the app's own token would go with the window when the old one ends the session, and the server does not say which it is.
const BY_TOKEN: &str = "This app is signed in with a token, so it cannot give one a new secret. Do that in the browser, or sign in here with your password first.";
const NO_ROTATE: &str = "This server cannot do that (Mattermost 12.0 and later).";

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Password,
    Email,
    Username,
    Mfa,
    Sessions,
    Tokens,
}

const TABS: [(Tab, &str); 6] = [(Tab::Password, "Password"), (Tab::Email, "Email"), (Tab::Username, "Username"), (Tab::Mfa, "Multi-factor"), (Tab::Sessions, "Sessions"), (Tab::Tokens, "Access tokens")];

/// What I need to know about my account and the server's rules.
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Account {
    email: String,
    username: String,
    /// "" for an account with a password here; otherwise who manages it ("ldap", "saml", "google"…).
    auth: String,
    mfa_on: bool,
    mfa_allowed: bool,
    mfa_enforced: bool,
    tokens_allowed: bool,
    /// The server's longest token life in days (0: tokens may live for ever).
    max_days: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sess {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) created: i64,
    pub(crate) active: i64,
    /// An access token's session: signing it out does not stop the token.
    pub(crate) token: bool,
}

#[derive(Debug, PartialEq)]
pub struct Token {
    pub(crate) id: String,
    description: String,
    pub(crate) active: bool,
    expires: i64,
}

/// One change to my account.
pub enum Act {
    Password { current: Secret, new: Secret },
    Email { email: String, password: Secret },
    Username(String),
    MfaSetup,
    MfaActivate(Secret),
    MfaRemove,
    Revoke(String),
    TokenCreate { description: String, expires_at: i64 },
    /// A new secret for a token; its description and expiry stay.
    TokenRotate { id: String, expires_at: i64 },
    TokenRevoke(String),
    TokenDisable(String),
    TokenEnable(String),
}

/// What a finished change left behind.
pub enum Done {
    Note(&'static str),
    /// The secret to type into the authenticator, and its QR picture.
    Mfa(Secret, Option<egui::ColorImage>),
    /// A new access token: shown once. `endless` is its id when an expiry was asked for and the server did not set one.
    Token { token: Secret, endless: Option<String> },
    /// My account as it is now, and what to say.
    Me(Box<Me>, &'static str),
    /// No usable answer: the change may or may not have been made (the reason).
    Lost(String),
}

pub enum Req {
    Account,
    Sessions,
    Tokens,
    Do(Act),
}

pub enum Reply {
    Account(Result<Account, String>),
    Sessions(Result<Vec<Sess>, String>),
    Tokens(Result<Vec<Token>, String>),
    Done(Result<Done, String>),
}

impl Req {
    /// The answer for a request that could not run (`bg` panicked or its queue was full).
    pub fn failed(kind: std::mem::Discriminant<Req>, e: String) -> Reply {
        use std::mem::discriminant;
        match kind {
            k if k == discriminant(&Req::Account) => Reply::Account(Err(e)),
            k if k == discriminant(&Req::Sessions) => Reply::Sessions(Err(e)),
            k if k == discriminant(&Req::Tokens) => Reply::Tokens(Err(e)),
            _ => Reply::Done(Err(e)),
        }
    }
}

/// Runs on a worker thread.
pub fn perform(c: &Client, req: Req) -> Reply {
    let e = |x: Box<dyn std::error::Error>| x.to_string();
    match req {
        Req::Account => Reply::Account(c.get_value("/users/me").and_then(|me| Ok(account(&me, &c.get_value("/config/client?format=old")?))).map_err(e)),
        Req::Sessions => Reply::Sessions(c.get_value("/users/me/sessions").map(|v| sessions(&v)).map_err(e)),
        Req::Tokens => Reply::Tokens(all_tokens(|page| c.get_value(&format!("/users/me/tokens?page={page}&per_page={ROWS}"))).map_err(e)),
        Req::Do(act) => {
            let (method, path, body) = request(&act);
            Reply::Done(outcome(&act, c.raw(method, path, Some(body))))
        }
    }
}

/// Page after page until a short one, at most `LIST_MAX`. The server gives no order: a token that moved between two pages is listed once.
fn all_tokens(read: impl Fn(usize) -> crate::api::R<Value>) -> crate::api::R<Vec<Token>> {
    let mut all: Vec<Token> = vec![];
    for page in 0..LIST_MAX / ROWS {
        let v = read(page)?;
        for t in tokens(&v) {
            if !all.iter().any(|a| a.id == t.id) {
                all.push(t);
            }
        }
        if v.as_array().is_none_or(|a| a.len() < ROWS) {
            break;
        }
    }
    Ok(all)
}

fn request(act: &Act) -> (&'static str, &'static str, Value) {
    match act {
        Act::Password { current, new } => ("PUT", "/users/me/password", json!({"current_password": current.0, "new_password": new.0})),
        Act::Email { email, password } => ("PUT", "/users/me/patch", json!({"email": email, "password": password.0})),
        Act::Username(name) => ("PUT", "/users/me/patch", json!({"username": name})),
        Act::MfaSetup => ("POST", "/users/me/mfa/generate", json!({})),
        Act::MfaActivate(code) => ("PUT", "/users/me/mfa", json!({"activate": true, "code": code.0.trim()})),
        Act::MfaRemove => ("PUT", "/users/me/mfa", json!({"activate": false})),
        Act::Revoke(id) => ("POST", "/users/me/sessions/revoke", json!({"session_id": id})),
        Act::TokenCreate { description, expires_at } => ("POST", "/users/me/tokens", json!({"description": description, "expires_at": expires_at})),
        Act::TokenRotate { id, expires_at } => ("POST", "/users/tokens/rotate", json!({"token_id": id, "expires_at": expires_at})),
        Act::TokenRevoke(id) => ("POST", "/users/tokens/revoke", json!({"token_id": id})),
        Act::TokenDisable(id) => ("POST", "/users/tokens/disable", json!({"token_id": id})),
        Act::TokenEnable(id) => ("POST", "/users/tokens/enable", json!({"token_id": id})),
    }
}

/// A refusal in the server's words is final. A transport error, a gateway error or an unreadable success may mean it was done.
fn outcome(act: &Act, r: Result<Value, Box<dyn std::error::Error>>) -> Result<Done, String> {
    match r {
        Ok(v) => done(act, v).or_else(|e| Ok(Done::Lost(e))),
        Err(x) => {
            let e = x.to_string();
            // (a token that is gone is a 404 too, with a reason of its own)
            let gone = matches!(x.downcast_ref(), Some(crate::api::Refusal { id, .. }) if id == "app.user_access_token.get_by_user.app_error");
            if matches!(act, Act::TokenRotate { .. }) && crate::api::status(&e) == Some(404) && !gone {
                return Err(NO_ROTATE.into());
            }
            if crate::api::may_have_happened(x.as_ref()) { Ok(Done::Lost(e)) } else { Err(e) }
        }
    }
}

fn done(act: &Act, mut v: Value) -> Result<Done, String> {
    // the string is moved out of the answer, not copied
    let take = |v: &mut Value| match v.take() {
        Value::String(s) if !s.is_empty() && s.len() <= SECRET_MAX => Ok(Secret(s)),
        _ => Err("The server's answer had no secret in it.".to_string()),
    };
    Ok(match act {
        Act::Password { .. } => Done::Note("Password changed."),
        Act::Email { email, .. } => {
            let me = my_account(v)?;
            let now = me.email.eq_ignore_ascii_case(email);
            Done::Me(me, if now { "Email address changed." } else { "Check the new address: the change takes effect when you follow the link the server sent there." })
        }
        Act::Username(name) => {
            let me = my_account(v)?;
            if me.username != *name {
                return Err("The server answered with another username.".into());
            }
            Done::Me(me, "Username changed.")
        }
        Act::MfaSetup => {
            let qr = v["qr_code"].as_str().and_then(qr_image);
            Done::Mfa(take(&mut v["secret"])?, qr)
        }
        Act::MfaActivate(_) => Done::Note("Multi-factor authentication is on."),
        Act::MfaRemove => Done::Note("Multi-factor authentication is off."),
        Act::Revoke(_) => Done::Note("That session was signed out."),
        Act::TokenCreate { expires_at, .. } | Act::TokenRotate { expires_at, .. } => {
            // released servers (10.11 to 11.7) ignore `expires_at` and make a token that lives for ever
            let endless = (*expires_at > 0 && v["expires_at"].as_i64().unwrap_or(0) <= 0).then(|| v["id"].as_str().and_then(|i| safe_id(i).ok()).unwrap_or("").to_string());
            Done::Token { token: take(&mut v["token"])?, endless }
        }
        Act::TokenRevoke(_) => Done::Note("Token deleted."),
        Act::TokenDisable(_) => Done::Note("Token disabled."),
        Act::TokenEnable(_) => Done::Note("Token enabled."),
    })
}

fn my_account(v: Value) -> Result<Box<Me>, String> {
    serde_json::from_value(v).map(Box::new).map_err(|_| "The server's answer could not be read.".to_string())
}

/// Why the server would refuse `name` as a username (`IsValidUsername` in its `model/user.go`; it lowercases first, as our caller does).
fn username_problem(name: &str) -> Option<&'static str> {
    if !(1..=USERNAME_MAX).contains(&name.len()) || !name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_')) {
        Some("Use 1 to 64 letters (a to z), digits, dots, dashes and underscores.")
    } else if matches!(name, "all" | "channel" | "matterbot" | "system") {
        Some("This username is reserved.")
    } else {
        None
    }
}

fn qr_image(b64: &str) -> Option<egui::ColorImage> {
    if b64.len() > QR_MAX {
        return None;
    }
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(BASE64_STANDARD.decode(b64).ok()?), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(QR_EDGE), Some(QR_EDGE));
    r.limits(limits);
    let img = r.decode().ok()?.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img))
}

fn account(me: &Value, config: &Value) -> Account {
    let s = |v: &Value, max| clean_to(v.as_str().unwrap_or(""), max);
    let on = |k: &str| config[k].as_str() == Some("true");
    Account {
        email: s(&me["email"], 128),
        username: s(&me["username"], USERNAME_MAX),
        auth: s(&me["auth_service"], 32),
        mfa_on: me["mfa_active"].as_bool().unwrap_or(false),
        mfa_allowed: on("EnableMultifactorAuthentication"),
        mfa_enforced: on("EnforceMultifactorAuthentication"),
        tokens_allowed: on("EnableUserAccessTokens"),
        max_days: config["MaximumPersonalAccessTokenLifetimeDays"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0),
    }
}

fn list_of(v: &Value) -> impl Iterator<Item = (&Value, String)> {
    v.as_array().into_iter().flatten().filter_map(|x| Some((x, safe_id(x["id"].as_str()?).ok()?.to_string())))
}

/// Newest activity first. The session token the server sends is blank and is not read.
pub(crate) fn sessions(v: &Value) -> Vec<Sess> {
    let mut list: Vec<Sess> = list_of(v)
        .map(|(x, id)| {
            let p = |k: &str| clean_to(x["props"][k].as_str().unwrap_or(""), 60);
            let app = [p("browser"), p("platform")].into_iter().find(|s| !s.is_empty()).map(|a| if a == UNKNOWN_APP { UNKNOWN_LABEL.into() } else { a });
            let mut label = match (app, p("os")) {
                (Some(a), o) if !o.is_empty() => format!("{a} on {o}"),
                (Some(a), _) => a,
                (None, o) if !o.is_empty() => o,
                _ => "Unknown device".to_string(),
            };
            if x["device_id"].as_str().is_some_and(|d| !d.is_empty()) {
                label.push_str(" (mobile app)");
            }
            let token = p("type") == "UserAccessToken";
            if token {
                label = "Access token".to_string();
            }
            Sess { id, label, token, created: x["create_at"].as_i64().unwrap_or(0), active: x["last_activity_at"].as_i64().unwrap_or(0) }
        })
        .collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.active));
    list.truncate(LIST_MAX);
    list
}

/// Only what is shown is kept: a `token` field, if a server sent one here, is never read.
fn tokens(v: &Value) -> Vec<Token> {
    list_of(v).take(ROWS).map(|(x, id)| Token { id, description: clean_to(x["description"].as_str().unwrap_or(""), DESCRIPTION_MAX), active: x["is_active"].as_bool().unwrap_or(false), expires: x["expires_at"].as_i64().unwrap_or(0) }).collect()
}

/// When a new token is to expire (0: never), or why that lifetime will not do. A minute short of the limit, so clocks may differ.
fn expiry(days: &str, max_days: u32, now_ms: i64) -> Result<i64, String> {
    let days = days.trim();
    let n: i64 = if days.is_empty() { 0 } else { days.parse().ok().filter(|n| (0..=36_500).contains(n)).ok_or("Days must be a number from 0 to 36500.")? };
    if max_days > 0 && (n == 0 || n > i64::from(max_days)) {
        return Err(format!("This server limits tokens to {max_days} days."));
    }
    Ok(if n == 0 { 0 } else { now_ms + n * DAY_MS - if max_days > 0 { 60_000 } else { 0 } })
}

#[derive(Default)]
struct Window {
    tab: Tab,
    account: Option<Result<Account, String>>,
    sessions: Option<Result<Vec<Sess>, String>>,
    tokens: Option<Result<Vec<Token>, String>>,
    /// Current password, new password, the new one again.
    old: Secret,
    new: Secret,
    again: Secret,
    email: String,
    email_password: Secret,
    username: String,
    mfa: Option<(Secret, Option<egui::TextureHandle>)>,
    code: Secret,
    description: String,
    days: String,
    /// A token just made: shown until dismissed, then gone.
    token: Option<Secret>,
    /// That token was asked to expire and will not: its id ("" if the server gave none).
    endless: Option<String>,
    /// How often "Show more" was pressed.
    more: usize,
    confirm: Option<(Confirm, Act)>,
    notice: Option<Result<String, String>>,
}

impl Window {
    /// What to read again after a change on this page.
    fn reload(&self) -> Req {
        match self.tab {
            Tab::Sessions => Req::Sessions,
            Tab::Tokens => Req::Tokens,
            _ => Req::Account,
        }
    }

    /// Leaving a page drops everything typed or shown on it.
    fn go(&mut self, tab: Tab) {
        // a failed account load is not kept, so that it is asked again
        *self = Window { tab, account: self.account.take().filter(Result::is_ok), ..Default::default() };
    }
}

#[derive(Default)]
pub struct SecurityState {
    win: Option<Window>,
    /// A change is on its way: no second one, and the window stays open for its answer (a new token is only in that answer).
    busy: bool,
    /// The current opening: answers of an earlier one are dropped.
    seq: u64,
}

fn date(ms: i64, h12: bool) -> String {
    when(ms).filter(|_| ms > 0).map_or_else(|| "unknown".to_string(), |t| crate::settings::full_date(&t, h12))
}

fn failed<T>(ui: &mut egui::Ui, list: &Option<Result<T, String>>) -> bool {
    match list {
        None => drop(ui.label(crate::kit::muted("Loading…"))),
        Some(Err(e)) => crate::kit::banner(ui, crate::kit::Tone::Error, &clean_to(e, 200)),
        Some(Ok(_)) => return false,
    }
    true
}

/// Under a list of `n` rows of which `shown` are drawn: a button for more, or that there may be others.
fn rest(ui: &mut egui::Ui, n: usize, shown: usize, more: &mut usize) {
    if n > shown {
        *more += usize::from(crate::kit::secondary(ui, &format!("Show more ({} left)", n - shown), true));
    } else if n >= LIST_MAX {
        ui.label(crate::kit::muted(&format!("Only {LIST_MAX} are shown.")));
    }
}

/// What a page needs to know: the server's name, whether its buttons work now, the clock, and whether this app signed in with a token.
#[derive(Clone, Copy)]
struct View<'a> {
    server: &'a str,
    on: bool,
    h12: bool,
    by_token: bool,
}

/// The page of the open tab. Returns a change to send at once; changes that need a yes are left in `w.confirm`.
fn page(ui: &mut egui::Ui, w: &mut Window, v: View) -> Option<Act> {
    if w.tab == Tab::Sessions {
        sessions_page(ui, w, v);
        return None;
    }
    if failed(ui, &w.account) {
        return None;
    }
    let Some(Ok(a)) = w.account.clone() else { return None };
    let managed = |ui: &mut egui::Ui, what: &str| drop(ui.label(format!("{what} of this account is managed by your sign-in service ({}). Change it there.", a.auth)));
    match w.tab {
        Tab::Password if !a.auth.is_empty() => managed(ui, "The password"),
        Tab::Password => return password_page(ui, w, v.on),
        Tab::Email if !a.auth.is_empty() => managed(ui, "The email address"),
        Tab::Email => return email_page(ui, w, &a, v.on),
        Tab::Username if !a.auth.is_empty() => managed(ui, "The username"),
        Tab::Username => return username_page(ui, w, &a, v.on),
        Tab::Mfa if !matches!(a.auth.as_str(), "" | "ldap") => managed(ui, "Multi-factor authentication"),
        Tab::Mfa => return mfa_page(ui, w, &a, v),
        Tab::Tokens => return tokens_page(ui, w, &a, v),
        Tab::Sessions => {}
    }
    None
}

fn sessions_page(ui: &mut egui::Ui, w: &mut Window, View { server, on, h12, .. }: View) {
    let shown = (w.more + 1) * ROWS;
    if failed(ui, &w.sessions) {
        return;
    }
    ui.label(crate::kit::muted("Places signed in to your account. The server does not say which one is this app."));
    for s in w.sessions.iter().flatten().flatten().take(shown) {
        ui.add_space(6.0);
        let top = ui.cursor().top();
        ui.label(RichText::new(&s.label).strong().color(pal().text));
        ui.label(crate::kit::caption(&format!("Last active {} · signed in {}", date(s.active, h12), date(s.created, h12))));
        if s.token {
            ui.label(crate::kit::caption("Signing this out would not stop the token. Disable or delete it under Access tokens."));
        } else {
            crate::kit::in_row(ui, &s.label, |ui| {
                if crate::kit::secondary(ui, "Sign out…", on) {
                    let c = Confirm::new(server, "Sign out", &format!("the session \"{}\"", s.label), &format!("Last active {}. That device must sign in again.", date(s.active, h12))).button("Sign out").risk("If it is the one this app uses, you are signed out here.").target(crate::tether::key("session", &s.id));
                    w.confirm = Some((c, Act::Revoke(s.id.clone())));
                }
            });
        }
        crate::tether::mark(ui, "session", &s.id, egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top() - ui.spacing().item_spacing.y));
    }
    rest(ui, w.sessions.iter().flatten().map(Vec::len).sum(), shown, &mut w.more);
}

fn password_page(ui: &mut egui::Ui, w: &mut Window, on: bool) -> Option<Act> {
    let mut act = None;
    crate::kit::Field::new("Current password", &mut w.old.0).password().max(PASSWORD_MAX).show(ui);
    crate::kit::Field::new("New password", &mut w.new.0).password().max(PASSWORD_MAX).show(ui);
    let last = crate::kit::Field::new("New password again", &mut w.again.0).password().max(PASSWORD_MAX).show(ui);
    let differ = !w.again.0.is_empty() && w.new.0 != w.again.0;
    if differ {
        ui.colored_label(pal().danger, "The two new passwords differ.");
    }
    let ready = on && !w.old.0.is_empty() && !w.new.0.is_empty() && w.new.0 == w.again.0 && w.new.0.len() <= PASSWORD_MAX;
    let enter = last.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.add_space(8.0);
    if (crate::kit::primary(ui, "Change password", ready) || enter) && ready {
        act = Some(Act::Password { current: std::mem::take(&mut w.old), new: std::mem::take(&mut w.new) });
        w.again = Secret::default();
    }
    act
}

fn email_page(ui: &mut egui::Ui, w: &mut Window, a: &Account, on: bool) -> Option<Act> {
    let mut act = None;
    ui.label(format!("Your email address is {}.", a.email));
    crate::kit::Field::new("New email address", &mut w.email).max(128).show(ui);
    let last = crate::kit::Field::new("Current password", &mut w.email_password.0).password().max(PASSWORD_MAX).show(ui);
    let email = w.email.trim();
    let ready = on && email.contains('@') && !email.eq_ignore_ascii_case(&a.email) && !w.email_password.0.is_empty();
    let enter = last.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.add_space(8.0);
    if (crate::kit::primary(ui, "Change email", ready) || enter) && ready {
        act = Some(Act::Email { email: email.to_string(), password: std::mem::take(&mut w.email_password) });
    }
    act
}

fn username_page(ui: &mut egui::Ui, w: &mut Window, a: &Account, on: bool) -> Option<Act> {
    let mut act = None;
    ui.label(format!("Your username is @{}.", a.username));
    let field = crate::kit::Field::new("New username", &mut w.username).help("The server may lock usernames. Text that mentions the old name stays as it is.").max(USERNAME_MAX).show(ui);
    let name = w.username.trim().to_lowercase();
    let problem = username_problem(&name).filter(|_| !name.is_empty());
    if let Some(p) = problem {
        ui.colored_label(pal().danger, p);
    }
    let ready = on && !name.is_empty() && problem.is_none() && name != a.username;
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.add_space(8.0);
    if (crate::kit::primary(ui, "Change username", ready) || enter) && ready {
        act = Some(Act::Username(name));
    }
    act
}

fn mfa_page(ui: &mut egui::Ui, w: &mut Window, a: &Account, View { server, on, .. }: View) -> Option<Act> {
    let mut act = None;
    if a.mfa_on {
        ui.label("Multi-factor authentication is on: signing in asks for a code from your authenticator app.");
        if a.mfa_enforced {
            ui.label(crate::kit::muted("This server requires it: if you remove it, you must set it up again to go on using the server."));
        }
        ui.add_space(8.0);
        if crate::kit::secondary(ui, "Remove…", on) {
            let c = Confirm::new(server, "Remove multi-factor from", "your account", "Multi-factor authentication is switched off.").button("Remove").risk(if a.mfa_enforced { "This server requires it: you must set it up again before you can go on using the server." } else { "Your password alone will sign in." });
            w.confirm = Some((c, Act::MfaRemove));
        }
        return None;
    }
    if !a.mfa_allowed {
        ui.label("Multi-factor authentication is switched off on this server.");
        return None;
    }
    match &w.mfa {
        None => {
            ui.label("Protect your account with a second step: a code from an authenticator app.");
            ui.add_space(8.0);
            if crate::kit::primary(ui, "Set up", on) {
                act = Some(Act::MfaSetup);
            }
        }
        Some((secret, qr)) => {
            ui.label("1. Scan this with your authenticator app, or type the key in.");
            if let Some(t) = qr {
                ui.add(egui::Image::new(t).max_width(200.0).alt_text("QR code of the key below"));
            }
            ui.add(egui::Label::new(RichText::new(&secret.0).monospace()).selectable(true).wrap());
            ui.add_space(8.0);
            ui.label("2. Type the code the app shows.");
            let field = crate::kit::Field::new("Code", &mut w.code.0).password().max(16).show(ui);
            let ready = on && !w.code.0.trim().is_empty();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (crate::kit::primary(ui, "Turn on", ready) || enter) && ready {
                act = Some(Act::MfaActivate(std::mem::take(&mut w.code)));
            }
        }
    }
    act
}

/// The token just made, until it is saved.
fn new_token(ui: &mut egui::Ui, w: &mut Window, View { server, on, .. }: View) {
    let Some(t) = &w.token else { return };
    ui.label(RichText::new("Your new token. Copy it now: it will not be shown again.").strong().color(pal().warn_text));
    ui.add(egui::Label::new(RichText::new(&t.0).monospace()).selectable(true).wrap());
    if let Some(id) = &w.endless {
        ui.colored_label(pal().danger, "This server ignored the expiry: this token NEVER expires.");
        if !id.is_empty() && crate::kit::secondary(ui, "Delete it…", on) {
            let c = Confirm::new(server, "Delete", "the new token", "It stops working. This cannot be undone.");
            w.confirm = Some((c, Act::TokenRevoke(id.clone())));
        }
    }
    let mut saved = false;
    ui.horizontal(|ui| {
        if crate::kit::primary(ui, "Copy", true) {
            ui.ctx().copy_text(t.0.clone());
        }
        saved = crate::kit::secondary(ui, "I have saved it", true);
    });
    if saved {
        (w.token, w.endless) = (None, None);
    }
}

fn tokens_page(ui: &mut egui::Ui, w: &mut Window, a: &Account, v: View) -> Option<Act> {
    if w.token.is_some() {
        new_token(ui, w, v);
        return None;
    }
    let (mut act, on, shown) = (None, v.on, (w.more + 1) * ROWS);
    ui.label(crate::kit::muted("A token signs a script or app in as you. Treat it like your password."));
    if a.tokens_allowed {
        crate::kit::Field::new("What is it for", &mut w.description).max(DESCRIPTION_MAX).show(ui);
        let help = if a.max_days > 0 { format!("At most {} days.", a.max_days) } else { "0 or empty: it never expires. Older servers ignore this and make tokens that never expire.".to_string() };
        crate::kit::Field::new("Expires after (days)", &mut w.days).help(&help).max(5).show(ui);
        let description = w.description.trim();
        let when = expiry(&w.days, a.max_days, jiff::Timestamp::now().as_millisecond());
        if let Err(e) = &when {
            ui.colored_label(pal().danger, e);
        }
        if crate::kit::primary(ui, "Create token", on && matches!(w.tokens, Some(Ok(_))) && !description.is_empty() && description.len() <= DESCRIPTION_MAX && when.is_ok())
            && let Ok(expires_at) = when
        {
            act = Some(Act::TokenCreate { description: description.to_string(), expires_at });
        }
    } else {
        ui.label("This server does not let you create personal access tokens.");
    }
    ui.add_space(12.0);
    if failed(ui, &w.tokens) {
        return act;
    }
    let list = w.tokens.iter().flatten().flatten();
    if list.clone().next().is_none() {
        ui.label(crate::kit::muted("You have no tokens."));
    } else if v.by_token && a.tokens_allowed {
        ui.label(crate::kit::muted(BY_TOKEN));
    }
    for t in list.take(shown) {
        token_row(ui, t, a, v, &mut w.confirm);
    }
    rest(ui, w.tokens.iter().flatten().map(Vec::len).sum(), shown, &mut w.more);
    act
}

fn token_row(ui: &mut egui::Ui, t: &Token, a: &Account, View { server, on, h12, by_token }: View, confirm: &mut Option<(Confirm, Act)>) {
    ui.add_space(6.0);
    ui.label(RichText::new(&t.description).strong().color(pal().text));
    let life = if t.expires > 0 { format!("expires {}", date(t.expires, h12)) } else { "never expires".to_string() };
    ui.label(crate::kit::caption(&format!("{} · {life}", if t.active { "Active" } else { "Disabled" })));
    ui.horizontal(|ui| crate::kit::in_row(ui, &t.description, |ui| {
        let object = format!("the token \"{}\"", t.description);
        if t.active && crate::kit::secondary(ui, "Disable…", on) {
            let c = Confirm::new(server, "Disable", &object, "Whatever uses it stops working until it is enabled again.").risk(OWN_TOKEN);
            *confirm = Some((c, Act::TokenDisable(t.id.clone())));
        }
        let expired = t.expires > 0 && t.expires <= jiff::Timestamp::now().as_millisecond();
        if t.active && a.tokens_allowed && !expired && !by_token && crate::kit::secondary(ui, "New secret…", on) {
            let c = Confirm::new(server, "Make a new secret for", &object, "The old one stops working at once. The new one is shown once; the expiry stays.").button("Make a new secret");
            *confirm = Some((c, Act::TokenRotate { id: t.id.clone(), expires_at: t.expires }));
        }
        if !t.active && crate::kit::secondary(ui, "Enable", on) {
            let c = Confirm::new(server, "Enable", &object, "Whatever holds it can sign in as you again.");
            *confirm = Some((c, Act::TokenEnable(t.id.clone())));
        }
        if crate::kit::secondary(ui, "Delete…", on) {
            let c = Confirm::new(server, "Delete", &object, "Whatever uses it stops working. This cannot be undone.").risk(OWN_TOKEN);
            *confirm = Some((c, Act::TokenRevoke(t.id.clone())));
        }
    }));
}

impl App {
    pub fn security_modal(&self) -> bool {
        self.security.win.is_some()
    }

    pub fn open_security(&mut self) {
        self.security.seq += 1;
        crate::dialog::forget_discard(&self.ctx, "security"); // a question left open when the last session ended
        self.security.win = Some(Window::default());
        self.security_send(Req::Account);
        if self.demo.is_some() {
            self.on_security(self.security.seq, Reply::Account(Ok(account(&json!({"email": "tj@example.com", "username": "tj"}), &json!({"EnableMultifactorAuthentication": "true", "EnableUserAccessTokens": "true"})))));
        }
    }

    fn security_send(&mut self, req: Req) {
        self.cmd(Cmd::Security(self.security.seq, req));
    }

    pub fn on_security(&mut self, seq: u64, reply: Reply) {
        if seq != self.security.seq {
            return; // the window cannot close while a change is on its way, so this is never the answer `busy` waits for
        }
        if matches!(reply, Reply::Done(_)) {
            self.security.busy = false;
        }
        let Some(w) = self.security.win.as_mut() else { return };
        let mut reload = None;
        match reply {
            // a later read that fails keeps the good one: without it the page would hide a new token or key
            Reply::Account(Err(_)) if matches!(w.account, Some(Ok(_))) => {}
            Reply::Account(r) => {
                if r.as_ref().is_ok_and(|a| a.mfa_on) {
                    (w.mfa, w.code) = (None, Secret::default());
                }
                let name = r.as_ref().map_or_else(|_| String::new(), |a| a.username.clone());
                w.account = Some(r);
                self.take_username(&name); // changed elsewhere, or by a change whose answer was lost
            }
            Reply::Sessions(r) => w.sessions = Some(r),
            Reply::Tokens(r) => w.tokens = Some(r),
            Reply::Done(Err(e)) => w.notice = Some(Err(clean_to(&e, 200))),
            Reply::Done(Ok(Done::Note(n))) => {
                w.notice = Some(Ok(n.to_string()));
                (w.mfa, w.code, w.token, w.endless) = (None, Secret::default(), None, None);
                reload = Some(w.reload());
            }
            Reply::Done(Ok(Done::Lost(e))) => {
                let check = match w.tab {
                    Tab::Password => "The password may have been changed: if the old one is refused, use the new one.",
                    Tab::Tokens => "The change may have been made: check the list. A new token or secret you were not shown is lost: delete it or make a new secret.",
                    _ => "The change may have been made: check before trying again.",
                };
                w.notice = Some(Err(clean_to(&format!("No clear answer from the server. {check} ({e})"), 300)));
                reload = Some(w.reload());
                (w.sessions, w.tokens) = (None, None);
            }
            Reply::Done(Ok(Done::Mfa(secret, qr))) => {
                let qr = qr.map(|i| self.ctx.load_texture("security-qr", i, egui::TextureOptions::NEAREST));
                w.mfa = Some((secret, qr));
            }
            // the page it belongs to is the one that asked: nothing else can be open while the answer is on its way
            Reply::Done(Ok(Done::Token { token, endless })) => {
                (w.token, w.endless) = (Some(token), endless);
                w.description.clear();
                reload = Some(Req::Tokens);
            }
            Reply::Done(Ok(Done::Me(me, note))) => {
                w.notice = Some(Ok(note.to_string()));
                (w.email, w.username) = Default::default();
                reload = Some(Req::Account);
                if me.id == self.my_id() {
                    self.take_username(&me.username);
                    self.notif.prefs = notify::Prefs::of(&me); // the server drops the old name from my mention words too
                    self.me = Some(*me);
                }
            }
        }
        if let Some(r) = reload {
            self.security_send(r);
        }
    }

    /// My username is now `new`: my own messages, what counts as a mention of me, and the name the sign-in form offers.
    fn take_username(&mut self, new: &str) {
        let Some(me) = self.me.as_mut().filter(|m| m.username != new && username_problem(new).is_none()) else { return };
        let old = std::mem::replace(&mut me.username, new.to_string());
        // the server drops the old name from my mention words, so the copy here must too
        if let Some(Value::String(keys)) = me.notify_props.as_mut().and_then(|p| p.get_mut("mention_keys")) {
            *keys = keys.split(',').filter(|k| !k.trim().trim_start_matches('@').eq_ignore_ascii_case(&old)).collect::<Vec<_>>().join(",");
        }
        self.names.insert(me.id.clone(), new.to_string());
        self.notif.prefs = notify::Prefs::of(me);
        if self.login.user.trim().eq_ignore_ascii_case(&old) {
            self.login.user = new.to_string();
            self.save_settings();
        }
    }

    pub fn security_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut w) = self.security.win.take() else { return };
        let (busy, h12, by_token) = (self.security.busy, self.settings.is_12h(&self.lang), self.token_login);
        let mut act = None;
        let mut go = None;
        let before = w.tab;
        // a token on screen cannot be fetched again: closing asks first
        let out = crate::dialog::Dialog::new("security", "Security").size(crate::dialog::Size::Large).keep_on_backdrop().dirty(w.token.is_some()).show(ui, |ui, d| {
            d.body(ui, |ui, area| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);
                ui.allocate_ui_with_layout(area, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    crate::settings::side_pane(ui, area, 150.0, |ui| {
                        for (t, name) in TABS {
                            if ui.add_enabled(!busy && w.token.is_none(), egui::Button::selectable(w.tab == t, name)).clicked() {
                                go = Some(t);
                            }
                        }
                    });
                    crate::settings::page_pane(ui, area, 150.0, ("security_page", before as u8), |ui| {
                        if let Some(n) = &w.notice {
                            match n {
                                Ok(m) => crate::kit::banner(ui, crate::kit::Tone::Info, m),
                                Err(m) => crate::kit::banner(ui, crate::kit::Tone::Error, m),
                            }
                        }
                        if busy {
                            ui.label(crate::kit::muted("Working…"));
                        }
                        let on = !busy && w.confirm.is_none();
                        act = page(ui, &mut w, View { server: &self.server, on, h12, by_token });
                    });
                });
            });
        });
        // drawn after the window, so that it is on top
        if let Some((mut c, a)) = w.confirm.take() {
            match c.show(ui) {
                Confirmed::Pending => w.confirm = Some((c, a)),
                Confirmed::Confirmed => act = Some(a),
                Confirmed::Cancelled => {}
            }
        }
        if let Some(t) = go {
            w.go(t);
            if w.account.is_none() {
                self.security_send(Req::Account);
            }
            match t {
                Tab::Sessions => self.security_send(Req::Sessions),
                Tab::Tokens => self.security_send(Req::Tokens),
                _ => {}
            }
        }
        if out.close && !busy {
            return; // dropping the window zeroes what it held
        }
        self.security.win = Some(w);
        if let Some(a) = act.filter(|_| !busy) {
            if let Some(w) = self.security.win.as_mut() {
                w.notice = None;
            }
            self.security.busy = true;
            if self.demo.is_some() {
                self.on_security(self.security.seq, Reply::Done(Err("Demo mode: nothing was sent.".into())));
            } else {
                self.security_send(Req::Do(a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Security window with every session and token it can hold on screen ("Show more" to the end).
    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_security() {
        use crate::perfbench::{app_with, id, steady};
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 10);
        let all: Vec<Value> = (0..LIST_MAX).map(|n| json!({"id": id("s", n), "create_at": 1_797_000_000_000i64, "last_activity_at": 1_797_500_000_000i64, "description": format!("token {n}"), "is_active": true, "props": {"browser": "Chrome", "os": format!("Linux {n}")}})).collect();
        for tab in [Tab::Sessions, Tab::Tokens] {
            for more in [0, LIST_MAX / ROWS] {
                app.open_security();
                let w = app.security.win.as_mut().unwrap();
                w.account = Some(Ok(account(&json!({"email": "a@example.com", "username": "a", "roles": "system_user system_user_access_token"}), &json!({"EnableUserAccessTokens": "true"}))));
                (w.tab, w.more, w.sessions) = (tab, more, Some(Ok(sessions(&json!(all)))));
                w.tokens = Some(Ok(all.chunks(ROWS).flat_map(|c| tokens(&json!(c))).collect()));
                let mut t = 1.0;
                println!("security, 500 {}, \"Show more\" pressed {more} times: {:.2} ms/frame", if tab == Tab::Tokens { "tokens" } else { "sessions" }, steady(&ctx, &mut app, &mut t, 60));
            }
        }
    }

    fn secret(s: &str) -> Secret {
        Secret(s.to_string())
    }

    fn line(a: Act) -> String {
        let (m, p, b) = request(&a);
        format!("{m} {p} {b}")
    }

    #[test]
    fn the_requests_match_the_server() {
        let id = || "x".repeat(26);
        assert_eq!(line(Act::Password { current: secret("a"), new: secret("b") }), r#"PUT /users/me/password {"current_password":"a","new_password":"b"}"#);
        assert_eq!(line(Act::Email { email: "a@b.c".into(), password: secret("p") }), r#"PUT /users/me/patch {"email":"a@b.c","password":"p"}"#);
        assert_eq!(line(Act::Username("new.me".into())), r#"PUT /users/me/patch {"username":"new.me"}"#);
        assert_eq!(line(Act::MfaSetup), "POST /users/me/mfa/generate {}");
        assert_eq!(line(Act::MfaActivate(secret(" 123456 "))), r#"PUT /users/me/mfa {"activate":true,"code":"123456"}"#);
        assert_eq!(line(Act::MfaRemove), r#"PUT /users/me/mfa {"activate":false}"#);
        assert_eq!(line(Act::Revoke(id())), format!(r#"POST /users/me/sessions/revoke {{"session_id":"{}"}}"#, id()));
        assert_eq!(line(Act::TokenCreate { description: "ci".into(), expires_at: 0 }), r#"POST /users/me/tokens {"description":"ci","expires_at":0}"#);
        assert_eq!(line(Act::TokenRotate { id: id(), expires_at: 7 }), format!(r#"POST /users/tokens/rotate {{"expires_at":7,"token_id":"{}"}}"#, id()));
        for (act, verb) in [(Act::TokenRevoke(id()), "revoke"), (Act::TokenDisable(id()), "disable"), (Act::TokenEnable(id()), "enable")] {
            assert_eq!(line(act), format!(r#"POST /users/tokens/{verb} {{"token_id":"{}"}}"#, id()));
        }
    }

    #[test]
    fn a_secret_comes_out_of_its_answer_or_it_is_an_error() {
        let create = Act::TokenCreate { description: "d".into(), expires_at: 0 };
        assert!(matches!(done(&create, json!({"token": "abc"})), Ok(Done::Token { token, endless: None }) if token.0 == "abc"));
        assert!(done(&create, json!({"token": "a".repeat(SECRET_MAX + 1)})).is_err());
        assert!(done(&create, json!({})).is_err());
        assert!(done(&create, json!({"token": ""})).is_err());
        assert!(matches!(done(&Act::MfaSetup, json!({"secret": "S", "qr_code": "not base64!"})), Ok(Done::Mfa(s, None)) if s.0 == "S"));
    }

    #[test]
    fn a_qr_picture_is_decoded_within_limits() {
        let png = |edge: u32| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(edge, edge).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            BASE64_STANDARD.encode(bytes.into_inner())
        };
        assert_eq!(qr_image(&png(8)).map(|i| i.width()), Some(8));
        assert!(qr_image(&png(QR_EDGE + 1)).is_none());
        assert!(qr_image(&"A".repeat(QR_MAX + 4)).is_none());
    }

    #[test]
    fn server_lists_are_cleaned_and_bad_ids_dropped() {
        let (a, b) = ("a".repeat(26), "b".repeat(26));
        let s = sessions(&json!([{"id": a, "last_activity_at": 1, "props": {"browser": "Fire\u{202e}fox", "os": "Linux"}}, {"id": "../x"}, {"id": b, "last_activity_at": 2, "device_id": "apple:x", "props": {}}]));
        assert_eq!(s.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Unknown device (mobile app)", "Firefox on Linux"]);
        let t = tokens(&json!([{"id": a, "description": "c\ni", "is_active": true, "token": "leak"}, {"id": "../no"}]));
        assert_eq!(t, [Token { id: a, description: "ci".into(), active: true, expires: 0 }]);
        assert_eq!(sessions(&json!({"x": 1})), []);
        assert!(sessions(&json!([{"id": t[0].id, "props": {"browser": "Unknown/0.0", "os": "macOS"}}]))[0].label.contains("matterless"));
    }

    fn many(from: usize, n: usize) -> Value {
        (from..from + n).map(|i| json!({"id": format!("{i:026}")})).collect()
    }

    #[test]
    fn a_long_list_is_read_to_its_end_and_within_a_limit() {
        let asked = std::cell::Cell::new(0);
        let read = |pages: &[(usize, usize)]| {
            asked.set(0);
            all_tokens(|p| {
                asked.set(asked.get() + 1);
                Ok(pages.get(p).map_or(json!([]), |(from, n)| many(*from, *n)))
            }).map(|l| l.len()).unwrap()
        };
        assert_eq!((read(&[(0, 3)]), asked.get()), (3, 1));
        assert_eq!((read(&[(0, ROWS), (ROWS - 1, 5)]), asked.get()), (ROWS + 4, 2), "one moved to the next page: listed once");
        assert_eq!((read(&[(0, ROWS); 99]), asked.get()), (ROWS, LIST_MAX / ROWS), "a server that repeats itself for ever");
        assert!(all_tokens(|p| if p == 0 { Ok(many(0, ROWS)) } else { Err("timeout".into()) }).is_err(), "half a list is not taken for all");
        assert_eq!(sessions(&many(0, LIST_MAX + 1)).len(), LIST_MAX);
    }

    const VIEW: View = View { server: "s", on: true, h12: false, by_token: false };

    #[test]
    fn no_new_secret_is_offered_to_an_app_that_signed_in_with_a_token() {
        let ctx = egui::Context::default();
        let list = tokens(&json!([{"id": "a".repeat(26), "description": "d", "is_active": true}]));
        let mut w = Window { tab: Tab::Tokens, account: Some(Ok(Account { tokens_allowed: true, ..Default::default() })), tokens: Some(Ok(list)), ..Default::default() };
        let mut seen = |by_token| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(page(ui, &mut w, View { by_token, ..VIEW })));
            out.textures_delta.clear();
            let has = |what: &str| out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == what));
            (has("New secret…"), has(BY_TOKEN), has("Delete…"))
        };
        assert_eq!((seen(false), seen(true)), ((true, false, true), (false, true, true)));
    }

    #[test]
    fn a_server_without_new_secrets_is_told_from_a_token_that_is_gone() {
        let rotate = |id: &str| {
            let body = format!(r#"{{"id":"{id}","message":"m"}}"#);
            let base = crate::api::tests::scripted(move |_, _| Some(crate::api::tests::reply("404 Not Found", 0, &body)));
            let act = Act::TokenRotate { id: "a".repeat(26), expires_at: 0 };
            match perform(&Client::from_token(&base, "t").unwrap(), Req::Do(act)) {
                Reply::Done(Err(e)) => e,
                _ => panic!("done"),
            }
        };
        assert_eq!(rotate("api.context.404.app_error"), NO_ROTATE);
        assert_ne!(rotate("app.user_access_token.get_by_user.app_error"), NO_ROTATE);
    }

    #[test]
    fn a_long_list_is_drawn_a_part_at_a_time() {
        let ctx = egui::Context::default();
        let mut w = Window { tab: Tab::Sessions, sessions: Some(Ok(sessions(&many(0, 250)))), ..Default::default() };
        let mut rows = |more| {
            w.more = more;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(page(ui, &mut w, VIEW)));
            out.textures_delta.clear();
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Unknown device")).count()
        };
        assert!(rows(0) <= ROWS && rows(9) > ROWS);
    }

    #[test]
    fn the_account_follows_the_server_config() {
        let a = account(&json!({"email": "a@b.c", "mfa_active": true}), &json!({"EnableUserAccessTokens": "true", "MaximumPersonalAccessTokenLifetimeDays": "30"}));
        assert!(a.mfa_on && a.tokens_allowed && !a.mfa_allowed && a.auth.is_empty());
        assert_eq!(a.max_days, 30);
    }

    #[test]
    fn a_token_lifetime_follows_the_server_limit() {
        assert_eq!(expiry("", 0, 5), Ok(0));
        assert_eq!(expiry("1", 0, 5), Ok(5 + DAY_MS));
        assert_eq!(expiry("30", 30, 100_000), Ok(100_000 + 30 * DAY_MS - 60_000));
        for (days, max) in [("", 30), ("0", 30), ("31", 30), ("x", 0), ("-1", 0), ("99999", 0)] {
            assert!(expiry(days, max, 0).is_err(), "{days} {max}");
        }
    }

    #[test]
    fn late_and_refused_answers_and_leaving_a_page_keep_no_secret() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.open_security();
        let old = app.security.seq;
        app.security.win = None;
        app.open_security();
        app.security.busy = true;
        app.on_security(old, Reply::Done(Ok(Done::Token { token: secret("late"), endless: None })));
        assert!(app.security.busy && app.security.win.as_ref().is_some_and(|w| w.token.is_none()));
        app.on_security(app.security.seq, Reply::Done(Ok(Done::Token { token: secret("new"), endless: None })));
        assert!(!app.security.busy);
        let w = app.security.win.as_mut().unwrap();
        assert!(w.token.is_some());
        w.old.0.push('p');
        w.go(Tab::Email);
        assert!(w.token.is_none() && w.old.0.is_empty() && w.account.is_some());
        app.on_security(app.security.seq, Reply::Done(Err("401 Unauthorized: bad\u{202e} code".into())));
        assert_eq!(app.security.win.as_ref().and_then(|w| w.notice.clone()), Some(Err("401 Unauthorized: bad code".to_string())));
    }

    #[test]
    fn a_username_is_checked_as_the_server_does() {
        for ok in ["a", "1st", "tj.downes-2_x", "-", &"x".repeat(64)] {
            assert_eq!(username_problem(ok), None, "{ok}");
        }
        for bad in ["", "Tj", "a b", "a:b", "@a", "é", "all", "channel", "matterbot", "system", &"x".repeat(65)] {
            assert!(username_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn a_reply_with_another_username_is_not_called_a_success() {
        let act = Act::Username("new.me".into());
        let reply = |name: &str| outcome(&act, Ok(json!({"id": "u1", "username": name})));
        assert!(matches!(reply("new.me"), Ok(Done::Me(_, "Username changed."))));
        for name in ["old", "", "New.me", &"x".repeat(1 << 20)] {
            assert!(matches!(reply(name), Ok(Done::Lost(e)) if e.len() < 100));
        }
    }

    #[test]
    fn a_new_username_is_mine_everywhere_and_a_refusal_changes_nothing() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.drain();
        let mut me = app.me.clone().unwrap();
        let old = me.username.clone();
        app.login.user = old.to_uppercase();
        app.open_security();
        let hits = |app: &App, name: &str| format!("{:?}", app.notif.prefs).contains(&format!("\"@{name}\""));
        app.on_security(app.security.seq, Reply::Done(Err("400 Bad Request: An account with that username already exists.".into())));
        assert!(app.me.as_ref().unwrap().username == old && matches!(&app.security.win.as_ref().unwrap().notice, Some(Err(e)) if e.contains("already exists")));

        me.username = "new.me".into();
        app.on_security(app.security.seq, Reply::Done(Ok(Done::Me(Box::new(me.clone()), "Username changed."))));
        assert_eq!((app.me.as_ref().unwrap().username.as_str(), app.names[&me.id].as_str(), app.login.user.as_str()), ("new.me", "new.me", "new.me"));
        assert!(hits(&app, "new.me") && !hits(&app, &old));

        // the answer was lost: the account read again after it has the new name
        app.me.as_mut().unwrap().notify_props = Some([("mention_keys".to_string(), json!("new.me,@New.me,deploy"))].into());
        app.login.user = "me@example.com".into();
        app.on_security(app.security.seq, Reply::Account(Ok(account(&json!({"username": "third"}), &json!({})))));
        assert!(app.me.as_ref().unwrap().username == "third" && hits(&app, "third"));
        let words = format!("{:?}", app.notif.prefs);
        assert!(!words.contains("new.me") && words.contains("deploy"), "{words}");
        assert_eq!(app.login.user, "me@example.com", "signed in by email: that still works");
    }

    #[test]
    fn an_ignored_expiry_is_told_apart() {
        let id = "t".repeat(26);
        let ask = |expires_at| Act::TokenCreate { description: "d".into(), expires_at };
        let endless = |expires_at, answer| match done(&ask(expires_at), answer) {
            Ok(Done::Token { endless, .. }) => endless,
            _ => panic!("no token"),
        };
        assert_eq!(endless(9, json!({"id": id, "token": "x"})), Some(id.clone()));
        assert_eq!(endless(9, json!({"id": id, "token": "x", "expires_at": 0})), Some(id.clone()));
        assert_eq!(endless(9, json!({"id": id, "token": "x", "expires_at": 9})), None);
        assert_eq!(endless(0, json!({"id": id, "token": "x"})), None, "none asked");
    }

    #[test]
    fn a_token_session_is_marked() {
        let s = sessions(&json!([{"id": "a".repeat(26), "props": {"type": "UserAccessToken"}}, {"id": "b".repeat(26)}]));
        assert_eq!(s.iter().map(|s| s.token).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn a_lost_reply_is_not_called_a_failure_and_the_page_is_read_again() {
        let act = Act::MfaRemove;
        let err = |e: Box<dyn std::error::Error>| outcome(&act, Err(e));
        assert!(matches!(err(Box::new(ureq::Error::ConnectionFailed)), Ok(Done::Lost(_))));
        assert!(matches!(err("504 Gateway Timeout: x".into()), Ok(Done::Lost(_))));
        assert!(err("401 Unauthorized: wrong code".into()).is_err());
        assert!(err("501 Not Implemented: off".into()).is_err());
        assert!(matches!(outcome(&Act::TokenCreate { description: "d".into(), expires_at: 0 }, Ok(Value::Null)), Ok(Done::Lost(_))));

        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.open_security();
        let w = app.security.win.as_mut().unwrap();
        (w.tab, w.tokens) = (Tab::Tokens, Some(Ok(Vec::new())));
        app.security.busy = true;
        app.on_security(app.security.seq, Reply::Done(Ok(Done::Lost("timeout".into()))));
        let w = app.security.win.as_ref().unwrap();
        assert!(!app.security.busy && w.tokens.is_none(), "the old list is not trusted");
        assert!(matches!(&w.notice, Some(Err(m)) if m.contains("may have been made")));
    }

    #[test]
    fn a_later_failed_account_read_keeps_the_good_one() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.open_security();
        app.on_security(app.security.seq, Reply::Account(Err("timeout".into())));
        assert!(app.security.win.as_ref().is_some_and(|w| matches!(w.account, Some(Ok(_)))));
    }

    #[test]
    fn egui_keeps_no_history_of_a_typed_password() {
        let ctx = egui::Context::default();
        let mut typed = Secret::default();
        let (mut time, mut id) = (0.0, None);
        let mut frame = |typed: &mut Secret, events: Vec<egui::Event>| {
            time += 2.0; // long enough for egui to make an undo point
            if let Some(id) = id {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            let input = egui::RawInput { events, time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| id = Some(crate::kit::Field::new("Password", &mut typed.0).password().max(PASSWORD_MAX).show(ui).id));
            out.textures_delta.clear();
            id
        };
        frame(&mut typed, vec![]);
        let mut last = None;
        for t in ["sec", "ret"] {
            frame(&mut typed, vec![egui::Event::Text(t.into())]);
            last = frame(&mut typed, vec![]);
        }
        assert_eq!(typed.0, "secret", "the field was typed into");
        let state = egui::TextEdit::load_state(&ctx, last.unwrap()).unwrap();
        let other = (state.cursor.char_range().unwrap_or_default(), String::new());
        assert!(!state.undoer().has_undo(&other), "nothing to undo back to");
    }

    #[test]
    fn every_page_draws_and_sends_nothing_without_a_click() {
        let ctx = egui::Context::default();
        let mut w = Window { account: Some(Ok(Account { mfa_allowed: true, tokens_allowed: true, ..Default::default() })), sessions: Some(Ok(sessions(&json!([{"id": "a".repeat(26)}])))), tokens: Some(Ok(tokens(&json!([{"id": "a".repeat(26)}])))), ..Default::default() };
        w.mfa = Some((secret("KEY"), None));
        for (tab, _) in TABS {
            w.tab = tab;
            for auth in ["", "saml"] {
                if let Some(Ok(a)) = w.account.as_mut() {
                    a.auth = auth.into();
                }
                for _ in 0..3 {
                    let mut asked = false;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = page(ui, &mut w, VIEW).is_some());
                    out.textures_delta.clear();
                    assert!(!asked && w.confirm.is_none(), "{tab:?}");
                }
            }
        }
    }
}
