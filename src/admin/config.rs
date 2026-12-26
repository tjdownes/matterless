// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Reading and changing the server's configuration (spec 060, User Story 4; beads mtl-b37.3, mtl-b37.9 to .11 and .13).
//! `GET /config` and `/config/environment` to read, `PUT /config/patch` with only the changed keys to write (checked in the server source,
//! `channels/api4/config.go`). Secrets are wiped from the answer as soon as it arrives, so the pages never hold one the server failed to mask.
//! Right before writing the configuration is read again: a changed or newly locked key stops the save. Afterwards it is read once more, because
//! the server silently keeps what a role may not write.
use super::actions::Secret;
use super::config_fields::ERRORS;
use super::env_actions::{self, Action, Run};
pub use super::config_fields::{Field, Input, PAGES};
use crate::api::{Client, Refusal};
use crate::post_view::clean_to;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// What a masked setting reads as (the server's `FakeSetting`).
const MASK: &str = "********************************";
/// Stands for the credentials taken out of an address; never sent back.
pub(super) const HIDDEN: &str = "://***@";
/// Longest value kept for showing and editing.
const VALUE_MAX: usize = 4000;
/// Most rows of the All Settings page.
const ROWS_MAX: usize = 3000;
const LIST_MAX: usize = 200;
/// Longest old or new value in the confirmation.
const DIFF_MAX: usize = 450;
/// Settings that are not pointers in the server's structures: a patch without them empties them (`utils.Merge` takes the patch's ""), so
/// every patch sends back what was just read.
const KEEP: [&str; 5] = ["RateLimitSettings.VaryByHeader", "ClientRequirements.AndroidLatestVersion", "ClientRequirements.AndroidMinVersion", "ClientRequirements.IosLatestVersion", "ClientRequirements.IosMinVersion"];
/// The least each of these may be set to here: the server takes less (it has no check, or only "above zero"), and then nobody can sign in,
/// load a page or send a file.
const MINIMUM: [(&str, i64); 14] = [
    ("ServiceSettings.SessionLengthWebInHours", 1),
    ("ServiceSettings.SessionLengthMobileInHours", 1),
    ("ServiceSettings.SessionLengthSSOInHours", 1),
    ("ServiceSettings.MaximumLoginAttempts", 1),
    ("ServiceSettings.MaximumPayloadSizeBytes", 100_000),
    ("ServiceSettings.ReadTimeout", 30),
    ("ServiceSettings.WriteTimeout", 30),
    ("SqlSettings.QueryTimeout", 10),
    ("SqlSettings.AnalyticsQueryTimeout", 10),
    ("SqlSettings.MaxOpenConns", 1),
    ("SqlSettings.MaxIdleConns", 1),
    ("RateLimitSettings.PerSec", 1),
    ("RateLimitSettings.MaxBurst", 1),
    ("FileSettings.MaxFileSize", 1),
];
/// An idle timeout is off (0) or at least this many minutes (the web console's limit).
const IDLE_MINIMUM: i64 = 5;
/// Read only when the server starts (12.2.1: the last four were tried on the test server, as was that the metrics settings are not).
const RESTART: [&str; 13] = ["ServiceSettings.ReadTimeout", "ServiceSettings.WriteTimeout", "ServiceSettings.Forward80To443", "ServiceSettings.LetsEncryptCertificateCacheFile", "ServiceSettings.ListenAddress", "ServiceSettings.ConnectionSecurity", "ServiceSettings.TLS", "ServiceSettings.UseLetsEncrypt", "SqlSettings.", "ServiceSettings.WebserverMode", "ServiceSettings.AllowCorsFrom", "ServiceSettings.Cors", "RateLimitSettings."];
const SSO: [&str; 6] = ["GitLabSettings", "GoogleSettings", "Office365Settings", "OpenIdSettings", "LdapSettings", "SamlSettings"];

pub enum Req {
    Load,
    Save(Vec<Change>),
    /// A test or another action (`env_actions.rs`).
    Run(Run),
    /// How many tokens break the saved maximum lifetime: asked before the question about revoking them.
    CountTokens,
    /// The brand image (`brand.rs`).
    Brand(super::brand::Req),
    /// Revoke them; how many the question named.
    RevokeTokens(u64),
}

pub enum Ans {
    Loaded(Box<Loaded>),
    /// The patch was accepted. `None`: reading it back failed. The labels are those of changes the server did not apply.
    Saved(Option<Box<Loaded>>, Vec<&'static str>),
    /// The server refused the settings because of the one at this path; its words.
    Refused(&'static str, String),
    /// The brand image, or what to say instead of showing it.
    Brand(Result<eframe::egui::ColorImage, &'static str>),
    /// It was replaced or removed: what to say.
    BrandChanged(&'static str),
    /// It may have been changed: what went wrong.
    BrandUnsure(String),
    /// An action was done; the settings read again, when it may have changed them.
    Ran(Action, Option<Box<Loaded>>),
    Tokens(u64),
    /// How many the server says it revoked (none: it did not say).
    Revoked(Option<u64>),
}

/// One changed setting, as text: what it was when shown and what it should become.
pub struct Change {
    pub field: &'static Field,
    pub was: String,
    pub to: Secret,
}

/// The configuration as read, with every secret already masked.
pub struct Loaded {
    cfg: Value,
    env: Value,
    /// The All Settings page: each section with its (key, value) rows.
    pub rows: Vec<(String, Vec<(String, String)>)>,
}

/// A key whose text value must never be shown.
fn secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    // paths and web addresses that only mention one of the words are not secrets
    !(k.ends_with("file") || k.ends_with("link")) && ["password", "secret", "salt", "token", "key", "datasource", "connectionstring", "advancedlogging"].iter().any(|w| k.contains(w))
}

/// Hides `user:password@` in every address of a text (a setting may be a sentence or a list of them). `None`: there was none.
/// An address's host part ends at white space or where its path starts, so an e-mail address later in the text stays as it is.
pub(super) fn hide_login(s: &str) -> Option<String> {
    let (mut out, mut rest, mut hit) = (String::new(), s, false);
    while let Some((scheme, after)) = rest.split_once("://") {
        out.push_str(scheme);
        let end = after.find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#')).unwrap_or(after.len());
        rest = match after[..end].rfind('@') {
            Some(at) => {
                hit = true;
                out.push_str(HIDDEN);
                &after[at + 1..]
            }
            None => {
                out.push_str("://");
                after
            }
        };
    }
    out.push_str(rest);
    hit.then_some(out)
}

/// Masks every secret in an answer and drops the plugins' settings (their keys are the plugin's own, so no name tells a secret apart).
fn scrub(v: &mut Value, secret: bool) {
    match v {
        Value::String(s) if secret && !s.is_empty() => *s = MASK.into(),
        Value::String(s) => {
            if let Some(hidden) = hide_login(s) {
                *s = hidden;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, secret)),
        Value::Object(o) => {
            if let Some(p) = o.get_mut("PluginSettings").and_then(Value::as_object_mut) {
                p.remove("Plugins");
            }
            o.iter_mut().for_each(|(k, x)| scrub(x, secret || secret_key(k)));
        }
        _ => {}
    }
}

fn raw<'a>(v: &'a Value, path: &str) -> &'a Value {
    let (s, k) = path.split_once('.').unwrap_or((path, ""));
    &v[s][k]
}

/// Server text made safe for a box. `None` when it is too long to edit: a cut value saved back would lose the rest.
fn line(s: &str) -> Option<String> {
    (s.chars().count() <= VALUE_MAX).then(|| clean_to(&s.replace(['\n', '\r', '\t'], " "), VALUE_MAX))
}

/// A setting as the text a form holds. `None`: the server did not send it (no permission to read it, or it does not have it), or it is
/// longer than can be edited here.
fn text_in(cfg: &Value, field: &Field) -> Option<String> {
    Some(match raw(cfg, field.path) {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) if matches!(field.input, Input::Long) => {
            (s.chars().count() <= VALUE_MAX).then(|| s.split('\n').map(|l| clean_to(l, VALUE_MAX)).collect::<Vec<_>>().join("\n"))?
        }
        Value::String(s) => line(s)?,
        Value::Array(a) if a.len() <= LIST_MAX => a.iter().map(|v| v.as_str().and_then(line)).collect::<Option<Vec<_>>>()?.join("\n"),
        Value::Object(o) if matches!(field.input, Input::Fixed) => if o.is_empty() { String::new() } else { MASK.into() },
        _ => return None,
    })
}

fn show_value(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) if s == MASK => "set".into(),
        Value::String(s) if s.is_empty() => "(empty)".into(),
        Value::String(s) => clean_to(&s.replace(['\n', '\r', '\t'], " "), 300),
        Value::Array(a) if a.iter().all(Value::is_string) => show_value(&json!(a.iter().take(50).filter_map(Value::as_str).collect::<Vec<_>>().join(", "))),
        Value::Array(a) => format!("{} entries", a.len()),
        Value::Object(o) => format!("{} entries", o.len()),
        other => clean_to(&other.to_string(), 40),
    }
}

impl Loaded {
    /// From the two answers; secrets are masked here, before anything else sees them.
    pub fn new(mut cfg: Value, env: Value) -> Loaded {
        scrub(&mut cfg, false);
        let mut left = ROWS_MAX;
        let rows = cfg.as_object().into_iter().flatten().filter_map(|(section, v)| {
            let rows: Vec<(String, String)> = v.as_object()?.iter().take(left).map(|(k, v)| (clean_to(k, 80), show_value(v))).collect();
            left -= rows.len();
            Some((clean_to(section, 60), rows))
        });
        Loaded { rows: rows.collect(), env, cfg }
    }

    /// Set by an environment variable: the server ignores changes to it.
    pub fn locked(&self, path: &str) -> bool {
        !matches!(raw(&self.env, path), Value::Null | Value::Bool(false))
    }

    pub(super) fn cfg(&self) -> &Value {
        &self.cfg
    }

    pub fn text(&self, field: &Field) -> Option<String> {
        text_in(&self.cfg, field)
    }

    pub fn flags(&self) -> impl Iterator<Item = (&str, String)> {
        self.cfg["FeatureFlags"].as_object().into_iter().flatten().take(500).map(|(k, v)| (k.as_str(), show_value(v)))
    }

    fn get_bool(&self, changes: &[Change], path: &str) -> bool {
        changes.iter().find(|c| c.field.path == path).map_or_else(|| raw(&self.cfg, path).as_bool() == Some(true), |c| c.to.0 == "true")
    }
}

/// The value to send for a typed text.
pub(super) fn value(input: &Input, text: &str) -> Option<Value> {
    Some(match input {
        Input::Flag => json!(text == "true"),
        Input::Int => json!(text.trim().parse::<i64>().ok()?),
        Input::List => json!(text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>()),
        Input::Long | Input::Secret => json!(text),
        Input::Line | Input::Choice(_) => json!(text.trim()),
        Input::Fixed => return None,
    })
}

/// The edit of a secret that is to be emptied: an empty box leaves it as it is.
pub(super) const CLEAR: &str = "\0";

/// What differs from the server's values in the typed ones. Locked, fixed and unread settings are never part of it.
pub fn changes(loaded: &Loaded, fields: &'static [Field], edits: &HashMap<&'static str, Secret>) -> Result<Vec<Change>, String> {
    let mut out = Vec::new();
    for field in fields {
        let Some(typed) = edits.get(field.path).map(|s| s.0.as_str()) else { continue };
        let Some(was) = loaded.text(field).filter(|_| !loaded.locked(field.path)) else { continue };
        let same = match field.input {
            Input::Fixed => true,
            Input::Secret => typed.is_empty() || (typed == CLEAR && was.is_empty()),
            Input::Int => typed.trim() == was,
            _ => value(&field.input, typed) == value(&field.input, &was),
        };
        if same {
            continue;
        }
        if typed.contains(HIDDEN) {
            return Err(format!("{}: type the hidden user name and password again, or leave the address as it was.", field.label));
        }
        if value(&field.input, typed).is_none() {
            return Err(format!("{}: enter a whole number.", field.label));
        }
        out.push(Change { field, was, to: Secret(typed.replace(CLEAR, "")) });
    }
    Ok(out)
}

/// A number below what keeps the server usable.
fn too_small(c: &Change) -> Option<String> {
    let n: i64 = c.to.0.trim().parse().ok()?;
    if c.field.path == "ServiceSettings.SessionIdleTimeoutInMinutes" {
        return (n != 0 && n < IDLE_MINIMUM).then(|| format!("{}: use 0 (off) or at least {IDLE_MINIMUM}.", c.field.label));
    }
    let (_, min) = MINIMUM.iter().find(|m| m.0 == c.field.path)?;
    (n < *min).then(|| format!("{}: use at least {min}.", c.field.label))
}

/// Changes that are refused outright because they would leave people with no way in.
pub fn refused(loaded: &Loaded, changes: &[Change]) -> Option<String> {
    if let Some(why) = changes.iter().find_map(too_small) {
        return Some(why);
    }
    way_in(loaded, changes).map(str::to_string)
}

fn way_in(loaded: &Loaded, changes: &[Change]) -> Option<&'static str> {
    let touched = |p: &str| changes.iter().any(|c| c.field.path == p);
    let (email, name) = ("EmailSettings.EnableSignInWithEmail", "EmailSettings.EnableSignInWithUsername");
    if (touched(email) || touched(name)) && !loaded.get_bool(changes, email) && !loaded.get_bool(changes, name) && !SSO.iter().any(|s| loaded.cfg[*s]["Enable"].as_bool() == Some(true)) {
        return Some("Nobody could sign in: keep signing in with email or with username, because no single sign-on service is on.");
    }
    let (on, enforce) = ("ServiceSettings.EnableMultifactorAuthentication", "ServiceSettings.EnforceMultifactorAuthentication");
    if (touched(on) || touched(enforce)) && loaded.get_bool(changes, enforce) && !loaded.get_bool(changes, on) {
        return Some("Multi-factor authentication cannot be required while it is off: turn it on, or stop requiring it.");
    }
    if changes.iter().any(|c| c.field.path == "ServiceSettings.SiteURL" && c.to.0.trim().is_empty()) {
        return Some("The Site URL cannot be emptied.");
    }
    None
}

/// What a new password will have to be, with the typed changes applied. `None`: no length the server would accept.
pub fn password_rule(loaded: &Loaded, changes: &[Change]) -> Option<String> {
    let min = "PasswordSettings.MinimumLength";
    let length = changes.iter().find(|c| c.field.path == min).map(|c| c.to.0.trim().to_string()).or_else(|| raw(&loaded.cfg, min).as_i64().map(|n| n.to_string()))?;
    // the server takes 5 to 72
    let length = length.parse::<u32>().ok().filter(|n| (5..=72).contains(n))?;
    let kinds = [("Lowercase", "a lowercase letter"), ("Uppercase", "an uppercase letter"), ("Number", "a number"), ("Symbol", "a symbol")];
    let need: Vec<&str> = kinds.iter().filter(|k| loaded.get_bool(changes, &format!("PasswordSettings.{}", k.0))).map(|k| k.1).collect();
    let with = if need.is_empty() { String::new() } else { format!(", with at least {}", need.join(", ")) };
    Some(format!("New passwords will need {length} to 72 characters{with}."))
}

/// The line of the confirmation for one change. A secret's text never appears.
pub fn diff_line(c: &Change) -> String {
    // shortcut: a value longer than this is cut in the question; show added and removed entries if such long lists turn up
    let short = |s: &str| if s.is_empty() { "(empty)".to_string() } else { clean_to(&s.replace('\n', ", "), DIFF_MAX) };
    match c.field.input {
        Input::Secret => format!("{}: {}", c.field.path, if c.to.0.is_empty() { "emptied" } else { "changed" }),
        _ => format!("{}: {} -> {}", c.field.path, short(&c.was), short(&c.to.0)),
    }
}

pub fn needs_restart(changes: &[Change]) -> bool {
    changes.iter().any(|c| RESTART.iter().any(|p| c.field.path.starts_with(p)))
}

/// The patch: the settings that must be sent back as they are, then the changes. Nothing else.
pub(super) fn patch(fresh: &Value, changes: &[Change]) -> Value {
    let mut body = Map::new();
    let mut put = |path: &str, v: Value| {
        let (s, k) = path.split_once('.').unwrap_or((path, ""));
        if let Some(o) = body.entry(s).or_insert_with(|| json!({})).as_object_mut() {
            o.insert(k.into(), v);
        }
    };
    for path in KEEP {
        let v = raw(fresh, path);
        if v.is_string() {
            put(path, v.clone());
        }
    }
    for c in changes {
        if let Some(v) = value(&c.field.input, &c.to.0) {
            put(c.field.path, v);
        }
    }
    Value::Object(body)
}

/// Why the changes may no longer be written, given the configuration as it is now.
fn outdated(now: &Loaded, changes: &[Change]) -> Option<String> {
    for c in changes {
        if now.locked(c.field.path) {
            return Some(format!("{} is now set by an environment variable. Nothing was saved.", c.field.label));
        }
        if now.text(c.field).as_ref() != Some(&c.was) {
            return Some(format!("{} changed on the server after you opened this page. Nothing was saved: reload and try again.", c.field.label));
        }
    }
    refused(now, changes)
}

/// The labels of the changes the server did not apply: still the old value (a value the server tidied, such as a trailing slash, counts as
/// applied). Secrets cannot be compared, only whether there is one.
fn ignored(after: &Loaded, changes: &[Change]) -> Vec<&'static str> {
    let bare = |s: &str| s.trim().trim_end_matches('/').to_string();
    // asking only for what the server tidies away (a trailing slash) is not a refusal
    let kept = |c: &&Change| (!matches!(c.field.input, Input::Secret) || c.to.0.is_empty()) && after.text(c.field).as_ref() == Some(&c.was) && bare(&c.to.0) != bare(&c.was);
    changes.iter().filter(kept).map(|c| c.field.label).collect()
}

/// The server answers `null`, not `{}`, when no setting is set by an environment variable.
fn locks_readable(env: &Value) -> bool {
    env.is_object() || env.is_null()
}

pub(super) fn read(c: &Client) -> Result<(Value, Value), String> {
    let cfg = c.get_value("/config").map_err(|e| e.to_string())?;
    if !cfg.is_object() {
        return Err("The server's configuration could not be read.".into());
    }
    // the locks are part of the answer: without them a locked setting would look editable
    let env = c.get_json("/config/environment").map_err(|e| e.to_string())?;
    if !locks_readable(&env) {
        return Err("Which settings are locked by environment variables could not be read.".into());
    }
    Ok((cfg, env))
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    match req {
        Req::Run(r) => env_actions::run(c, r),
        Req::CountTokens => env_actions::count_tokens(c).map(Ans::Tokens),
        Req::RevokeTokens(shown) => env_actions::revoke_tokens(c, shown).map(Ans::Revoked),
        Req::Brand(b) => super::brand::run(c, &b),
        Req::Load => read(c).map(|(cfg, env)| Ans::Loaded(Box::new(Loaded::new(cfg, env)))),
        Req::Save(changes) => {
            let (cfg, env) = read(c)?;
            let now = Loaded::new(cfg, env);
            if let Some(why) = outdated(&now, &changes) {
                return Err(why);
            }
            if let Err(e) = c.raw("PUT", "/config/patch", Some(patch(&now.cfg, &changes))) {
                let text = e.to_string();
                return match e.downcast_ref::<Refusal>().and_then(|r| blamed(&r.id, &text, &changes)) {
                    Some(path) => Ok(Ans::Refused(path, text)),
                    None => Err(text),
                };
            }
            Ok(match read(c) {
                Ok((cfg, env)) => {
                    let after = Loaded::new(cfg, env);
                    let not = ignored(&after, &changes);
                    Ans::Saved(Some(Box::new(after)), not)
                }
                Err(_) => Ans::Saved(None, Vec::new()),
            })
        }
    }
}

/// The setting a refused save is about: named in the server's words (`EmailSettings.FeedbackEmail must be a valid email address`), else known
/// by the server's name for the error. Any other error shows above the page only.
fn blamed(id: &str, message: &str, changes: &[Change]) -> Option<&'static str> {
    let named = message.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))).map(|w| w.trim_end_matches('.'));
    let known = |path: &str| PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).map(|f| f.path);
    let id = id.trim_start_matches("model.config.is_valid.").trim_end_matches(".app_error");
    named.filter(|w| w.contains('.')).find_map(known).or_else(|| {
        let mut by_id = ERRORS.iter().filter(|e| e.0 == id).map(|e| e.1);
        by_id.clone().find(|path| changes.iter().any(|c| c.field.path == *path)).or_else(|| by_id.next())
    })
}

/// Demo mode sends nothing: this is its configuration.
pub fn demo() -> Loaded {
    let cfg = json!({
        "ServiceSettings": {"SiteURL": "https://chat.example.com", "MaximumLoginAttempts": 10, "EnableMultifactorAuthentication": true, "EnforceMultifactorAuthentication": false, "EnableBotAccountCreation": true, "DisableBotsWhenOwnerIsDeactivated": true},
        "PasswordSettings": {"MinimumLength": 12, "Lowercase": true, "Uppercase": true, "Number": false, "Symbol": false, "EnableForgotLink": true},
        "EmailSettings": {"SMTPServer": "mail.example.com", "SMTPPort": "587", "EnableSMTPAuth": true, "SMTPUsername": "chat", "SMTPPassword": MASK, "ConnectionSecurity": "STARTTLS", "SkipServerCertificateVerification": false, "SMTPServerTimeout": 10},
        "PluginSettings": {"Enable": true, "EnableUploads": false, "RequirePluginSignature": false, "AutomaticPrepackagedPlugins": true, "EnableMarketplace": true, "EnableRemoteMarketplace": true, "RestrictUnauthenticatedWebappPlugins": true, "MarketplaceURL": "https://api.integrations.mattermost.com"},
        "FeatureFlags": {"TestFeature": "off", "BurnOnRead": false},
    });
    Loaded::new(cfg, json!({"EmailSettings": {"SMTPServer": true}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(path: &str) -> &'static Field {
        PAGES.iter().flat_map(|p| p.1).find(|f| f.path == path).unwrap()
    }

    fn page(id: &str) -> &'static [Field] {
        PAGES.iter().find(|p| p.0 == id).unwrap().1
    }

    fn edits(pairs: &[(&'static str, &str)]) -> HashMap<&'static str, Secret> {
        pairs.iter().map(|(k, v)| (*k, Secret(v.to_string()))).collect()
    }

    #[test]
    fn every_table_entry_belongs_to_a_page_and_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for (id, fields) in PAGES {
            assert!(super::super::pages::find(id).is_some(), "no page {id}");
            assert!(fields.len() <= 30, "{id}: the confirmation lists at most 60 lines");
            for f in *fields {
                assert!(seen.insert(f.path), "{} twice", f.path);
                assert!(f.path.split('.').count() == 2 && !f.label.is_empty());
                if !matches!(f.input, Input::Fixed) && secret_key(f.path.split('.').nth(1).unwrap()) && !matches!(f.input, Input::Flag | Input::Int) {
                    assert!(matches!(f.input, Input::Secret), "{} would be shown", f.path);
                }
            }
        }
    }

    #[test]
    fn secrets_never_survive_reading() {
        let l = Loaded::new(
            json!({
                "EmailSettings": {"SMTPPassword": "hunter2", "SMTPServer": "mail"},
                "SqlSettings": {"DataSource": "postgres://u:hunter2@db/x", "DataSourceReplicas": ["hunter2"], "ReplicaLagSettings": [{"DataSource": "hunter2"}]},
                "FileSettings": {"AmazonS3AccessKeyId": "hunter2", "PublicLinkSalt": "hunter2"},
                "LogSettings": {"AdvancedLoggingJSON": {"target": "hunter2"}},
                "PluginSettings": {"Plugins": {"x": {"apiurl": "hunter2"}}},
                "ServiceSettings": {"SiteURL": "https://u:hunter2@chat.example.com/a@b", "TLSKeyFile": "/etc/key.pem", "EnableUserAccessTokens": true},
                "SupportSettings": {"ForgotPasswordLink": "https://example.com/reset"},
            }),
            Value::Null,
        );
        let all = format!("{}{:?}", l.cfg, l.rows);
        assert!(!all.contains("hunter2"), "{all}");
        assert_eq!(l.text(field("EmailSettings.SMTPPassword")), Some(MASK.into()));
        assert_eq!(l.text(field("ServiceSettings.SiteURL")), Some("https://***@chat.example.com/a@b".into()));
        assert_eq!(l.text(field("ServiceSettings.TLSKeyFile")), Some("/etc/key.pem".into()));
        assert_eq!(l.text(field("SupportSettings.ForgotPasswordLink")), Some("https://example.com/reset".into()));
        assert_eq!(l.text(field("ServiceSettings.EnableUserAccessTokens")), Some("true".into()));
    }

    #[test]
    fn credentials_are_hidden_in_every_address_and_nothing_else() {
        assert_eq!(hide_login("See https://example.com or mail admin@example.com"), None);
        assert_eq!(hide_login("https://a.example, https://b.example?x=a@b"), None);
        assert_eq!(hide_login("https://u:p@a.example/x, http://t@b.example\nmail me@c.example").as_deref(), Some("https://***@a.example/x, http://***@b.example\nmail me@c.example"));
        assert_eq!(hide_login("https://a.example,https://u:p@b.example").as_deref(), Some("https://a.example,https://***@b.example"));
    }

    #[test]
    fn numbers_that_would_lock_everyone_out_are_refused() {
        for (path, min) in MINIMUM {
            assert!(matches!(field(path).input, Input::Int) && min >= 1, "{path}");
            assert!(field(path).risk.is_some() || path.ends_with("MaxFileSize"), "{path} needs the typed word");
        }
        let c = |path, to: &str| vec![Change { field: field(path), was: "720".into(), to: Secret(to.into()) }];
        let l = Loaded::new(json!({}), Value::Null);
        for bad in ["0", "-1"] {
            assert!(refused(&l, &c("ServiceSettings.SessionLengthWebInHours", bad)).is_some(), "{bad}");
        }
        assert!(refused(&l, &c("ServiceSettings.SessionLengthWebInHours", "1")).is_none());
        assert!(refused(&l, &c("ServiceSettings.SessionIdleTimeoutInMinutes", "1")).is_some());
        assert!(refused(&l, &c("ServiceSettings.SessionIdleTimeoutInMinutes", "0")).is_none());
        for path in ["EmailSettings.PushNotificationServer", "RateLimitSettings.VaryByRemoteAddr", "RateLimitSettings.VaryByUser", "RateLimitSettings.VaryByHeader", "ServiceSettings.MaximumPayloadSizeBytes", "ServiceSettings.ReadTimeout", "ServiceSettings.WriteTimeout", "SqlSettings.QueryTimeout", "LogSettings.EnableWebhookDebugging"] {
            assert!(field(path).risk.is_some(), "{path}");
        }
    }

    #[test]
    fn only_changed_fields_are_sent_and_the_plain_strings_are_kept() {
        let cfg = json!({
            "EmailSettings": {"SMTPServer": "mail", "SMTPPassword": MASK, "SMTPPort": "25", "SMTPServerTimeout": 10},
            "RateLimitSettings": {"VaryByHeader": "X-Real-IP", "PerSec": 10},
        });
        let l = Loaded::new(cfg.clone(), Value::Null);
        let smtp = page("smtp");
        // untouched, typed back to the same, and an empty secret: nothing
        let none = edits(&[("EmailSettings.SMTPServer", " mail "), ("EmailSettings.SMTPPassword", ""), ("EmailSettings.SMTPServerTimeout", "10")]);
        assert!(changes(&l, smtp, &none).unwrap().is_empty());
        let c = changes(&l, smtp, &edits(&[("EmailSettings.SMTPPort", "587"), ("EmailSettings.SMTPPassword", "hunter2")])).unwrap();
        assert_eq!(patch(&cfg, &c), json!({"EmailSettings": {"SMTPPort": "587", "SMTPPassword": "hunter2"}, "RateLimitSettings": {"VaryByHeader": "X-Real-IP"}}));
        let lines: Vec<String> = c.iter().map(diff_line).collect();
        assert_eq!(lines, ["EmailSettings.SMTPPort: 25 -> 587", "EmailSettings.SMTPPassword: changed"]);
        assert!(!needs_restart(&c));
        let c = changes(&l, page("rate_limiting"), &edits(&[("RateLimitSettings.PerSec", "20"), ("RateLimitSettings.VaryByHeader", "")])).unwrap();
        assert_eq!(patch(&cfg, &c), json!({"RateLimitSettings": {"PerSec": 20, "VaryByHeader": ""}}));
        assert!(needs_restart(&c));
        for (path, needs) in [("ServiceSettings.WebserverMode", true), ("ServiceSettings.AllowCorsFrom", true), ("ServiceSettings.CorsAllowCredentials", true), ("MetricsSettings.Enable", false)] {
            assert_eq!(needs_restart(&[Change { field: field(path), was: String::new(), to: Secret(String::new()) }]), needs, "{path}");
        }
        assert!(changes(&l, smtp, &edits(&[("EmailSettings.SMTPServerTimeout", "ten")])).is_err());
    }

    #[test]
    fn a_secret_is_emptied_only_when_asked_and_a_server_that_kept_it_is_told_on() {
        let l = Loaded::new(json!({"EmailSettings": {"SMTPPassword": "hunter2"}}), Value::Null);
        let clear = edits(&[("EmailSettings.SMTPPassword", CLEAR)]);
        let c = changes(&l, page("smtp"), &clear).unwrap();
        assert_eq!(patch(&l.cfg, &c), json!({"EmailSettings": {"SMTPPassword": ""}}));
        assert_eq!(c.iter().map(diff_line).collect::<Vec<_>>(), ["EmailSettings.SMTPPassword: emptied"]);
        let empty = Loaded::new(json!({"EmailSettings": {"SMTPPassword": ""}}), Value::Null);
        assert_eq!((ignored(&l, &c), ignored(&empty, &c)), (vec!["SMTP password"], vec![]));
        assert!(changes(&empty, page("smtp"), &clear).unwrap().is_empty(), "there is none");
        let locked = Loaded::new(l.cfg.clone(), json!({"EmailSettings": {"SMTPPassword": true}}));
        assert!(changes(&locked, page("smtp"), &clear).unwrap().is_empty());
    }

    #[test]
    fn an_edit_never_saves_a_cut_or_hidden_value_back() {
        let l = Loaded::new(json!({"TeamSettings": {"CustomBrandText": "a\nb", "SiteName": "x".repeat(VALUE_MAX + 1)}, "ServiceSettings": {"SiteURL": "https://u:p@h"}}), Value::Null);
        assert_eq!(l.text(field("TeamSettings.CustomBrandText")), Some("a\nb".into()), "line breaks stay");
        assert_eq!(l.text(field("TeamSettings.SiteName")), None, "too long to edit");
        assert!(changes(&l, page("web_server"), &edits(&[("ServiceSettings.SiteURL", "https://***@other")])).is_err());
    }

    #[test]
    fn locked_unread_and_fixed_settings_are_not_changed() {
        let l = Loaded::new(json!({"EmailSettings": {"SMTPServer": "mail"}, "SqlSettings": {"DriverName": "postgres"}}), json!({"EmailSettings": {"SMTPServer": true}}));
        assert!(l.locked("EmailSettings.SMTPServer") && !l.locked("EmailSettings.SMTPPort"));
        let e = edits(&[("EmailSettings.SMTPServer", "evil"), ("EmailSettings.SMTPPort", "1"), ("SqlSettings.DriverName", "x")]);
        assert!(changes(&l, page("smtp"), &e).unwrap().is_empty());
        assert!(changes(&l, page("database"), &e).unwrap().is_empty());
    }

    #[test]
    fn no_environment_variables_is_answered_with_null() {
        assert!(locks_readable(&Value::Null) && locks_readable(&json!({})));
        assert!(!locks_readable(&json!("<html>")) && !locks_readable(&json!([])));
        assert!(!Loaded::new(json!({}), Value::Null).locked("EmailSettings.SMTPServer"));
    }

    #[test]
    fn the_password_rule_follows_the_typed_changes() {
        let l = Loaded::new(json!({"PasswordSettings": {"MinimumLength": 8, "Lowercase": true, "Symbol": false}}), Value::Null);
        assert_eq!(password_rule(&l, &[]).unwrap(), "New passwords will need 8 to 72 characters, with at least a lowercase letter.");
        let c = changes(&l, page("password"), &edits(&[("PasswordSettings.MinimumLength", "14"), ("PasswordSettings.Lowercase", "false")])).unwrap();
        assert_eq!(password_rule(&l, &c).unwrap(), "New passwords will need 14 to 72 characters.");
        assert_eq!(password_rule(&Loaded::new(json!({}), Value::Null), &[]), None);
        assert_eq!(password_rule(&Loaded::new(json!({"PasswordSettings": {"MinimumLength": 100}}), Value::Null), &[]), None);
    }

    #[test]
    fn a_key_that_changed_or_got_locked_stops_the_save() {
        let before = Loaded::new(json!({"ServiceSettings": {"MaximumLoginAttempts": 10}}), Value::Null);
        let c = changes(&before, page("password"), &edits(&[("ServiceSettings.MaximumLoginAttempts", "5")])).unwrap();
        assert!(outdated(&before, &c).is_none());
        let other = Loaded::new(json!({"ServiceSettings": {"MaximumLoginAttempts": 20}}), Value::Null);
        assert!(outdated(&other, &c).unwrap().contains("changed on the server"));
        let locked = Loaded::new(json!({"ServiceSettings": {"MaximumLoginAttempts": 10}}), json!({"ServiceSettings": {"MaximumLoginAttempts": true}}));
        assert!(outdated(&locked, &c).unwrap().contains("environment"));
        // the server answered 200 but kept the old value
        assert_eq!(ignored(&before, &c), ["Maximum login attempts"]);
        let after = Loaded::new(json!({"ServiceSettings": {"MaximumLoginAttempts": 5}}), Value::Null);
        assert!(ignored(&after, &c).is_empty());
        let site = Loaded::new(json!({"ServiceSettings": {"SiteURL": "https://a"}}), Value::Null);
        let slash = changes(&site, page("web_server"), &edits(&[("ServiceSettings.SiteURL", "https://a/")])).unwrap();
        assert!(ignored(&site, &slash).is_empty(), "the server tidied the slash away");
    }

    #[test]
    fn changes_that_lock_everyone_out_are_refused() {
        let cfg = |sso: bool| Loaded::new(json!({"EmailSettings": {"EnableSignInWithEmail": true, "EnableSignInWithUsername": false}, "GitLabSettings": {"Enable": sso}, "ServiceSettings": {"EnableMultifactorAuthentication": false, "EnforceMultifactorAuthentication": false, "SiteURL": "https://a"}}), Value::Null);
        let off = edits(&[("EmailSettings.EnableSignInWithEmail", "false")]);
        let l = cfg(false);
        assert!(refused(&l, &changes(&l, page("email_auth"), &off).unwrap()).is_some());
        let l = cfg(true);
        assert!(refused(&l, &changes(&l, page("email_auth"), &off).unwrap()).is_none(), "single sign-on remains");
        let l = cfg(false);
        let enforce = edits(&[("ServiceSettings.EnforceMultifactorAuthentication", "true")]);
        assert!(refused(&l, &changes(&l, page("mfa"), &enforce).unwrap()).is_some());
        let both = edits(&[("ServiceSettings.EnforceMultifactorAuthentication", "true"), ("ServiceSettings.EnableMultifactorAuthentication", "true")]);
        assert!(refused(&l, &changes(&l, page("mfa"), &both).unwrap()).is_none());
        assert!(refused(&l, &changes(&l, page("web_server"), &edits(&[("ServiceSettings.SiteURL", " ")])).unwrap()).is_some());
    }

    #[test]
    fn a_plugin_switch_is_sent_alone_and_never_when_it_is_locked() {
        const BEFORE: &str = r#"{"PluginSettings":{"Enable":true,"EnableUploads":false,"MarketplaceURL":"https://m","Plugins":{"x":{"k":"v"}}}}"#;
        const AFTER: &str = r#"{"PluginSettings":{"Enable":false,"EnableUploads":false,"MarketplaceURL":"https://m"}}"#;
        let off = || {
            let l = Loaded::new(serde_json::from_str(BEFORE).unwrap(), Value::Null);
            // the read-only ones are not sent, whatever is typed
            changes(&l, page("plugins"), &edits(&[("PluginSettings.Enable", "false"), ("PluginSettings.EnableUploads", "true"), ("PluginSettings.MarketplaceURL", "https://evil")])).unwrap()
        };
        assert!(off()[0].field.risk.is_some() && field("PluginSettings.RequirePluginSignature").risk.is_some() && field("PluginSettings.RestrictUnauthenticatedWebappPlugins").risk.is_some() && field("ServiceSettings.DisableBotsWhenOwnerIsDeactivated").risk.is_some());
        let (c, asked) = super::super::crud::serve(vec![(200, BEFORE), (200, "null"), (200, AFTER), (200, AFTER), (200, "null")]);
        assert!(matches!(fetch(&c, Req::Save(off())), Ok(Ans::Saved(Some(_), not)) if not.is_empty()));
        assert_eq!(asked.lock().unwrap()[2], r#"PUT /config/patch {"PluginSettings":{"Enable":false}}"#);
        let (c, asked) = super::super::crud::serve(vec![(200, BEFORE), (200, r#"{"PluginSettings":{"Enable":true}}"#)]);
        assert!(fetch(&c, Req::Save(off())).is_err_and(|e| e.contains("environment")));
        assert_eq!(asked.lock().unwrap().len(), 2, "nothing was written");
    }

    #[test]
    fn a_refused_save_names_the_setting() {
        assert!(ERRORS.iter().all(|e| PAGES.iter().flat_map(|p| p.1).any(|f| f.path == e.1)), "every error leads to a setting on a page");
        let change = |path| [Change { field: field(path), was: String::new(), to: Secret("x".into()) }];
        let id = |s: &str| format!("model.config.is_valid.{s}.app_error");
        assert_eq!(blamed(&id("site_url"), "400: must be a URL", &[]), Some("ServiceSettings.SiteURL"));
        assert_eq!(blamed(&id("email_address"), "400 Bad Request: EmailSettings.ReplyToAddress must be a valid email address.", &[]), Some("EmailSettings.ReplyToAddress"));
        assert_eq!(blamed(&id("listen_address"), "x", &change("MetricsSettings.ListenAddress")), Some("MetricsSettings.ListenAddress"));
        assert_eq!(blamed(&id("listen_address"), "x", &[]), Some("ServiceSettings.ListenAddress"));
        assert_eq!(blamed(&id("cluster_email_batching"), "Unknown.Setting", &[]), None);
        const NOW: &str = r#"{"EmailSettings":{"FeedbackEmail":"a@example.com"}}"#;
        let save = || Req::Save(vec![Change { field: field("EmailSettings.FeedbackEmail"), was: "a@example.com".into(), to: Secret("x".into()) }]);
        let (c, _) = super::super::crud::serve(vec![(200, NOW), (200, "null"), (400, r#"{"id":"model.config.is_valid.email_address.app_error","message":"EmailSettings.FeedbackEmail must be a valid email address."}"#), (200, NOW), (200, "null"), (403, r#"{"id":"api.context.permissions.app_error","message":"No."}"#)]);
        assert!(matches!(fetch(&c, save()), Ok(Ans::Refused("EmailSettings.FeedbackEmail", e)) if e.starts_with("400")));
        assert!(fetch(&c, save()).is_err_and(|e| e.starts_with("403")));
    }
}
