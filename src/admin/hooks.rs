// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Incoming and outgoing webhooks and custom slash commands of one team (spec 060, beads mtl-b37.16 and .17): the fields, the requests and what
//! is kept of the answers. The page is `hooks_ui.rs`.
//! A webhook's URL and every token are secrets: list rows never hold a token, nothing here is `Debug`, stored or logged, and the one open
//! object is dropped with its page. Server data is hostile: everything shown is cleaned and capped, ids are checked.
//! Endpoints, methods and checks were read in the server source (`channels/api4/webhook.go`, `command.go`, `channels/app/webhook.go`).
use super::list::{PER_PAGE, cl, friendly, ms, page_of};
use crate::api::{Client, safe_id};
use serde_json::{Map, Value, json};

/// Most teams offered and most custom commands listed (the server does not page commands).
/// shortcut: teams beyond the first 200 are not offered; add a search box if a server has more.
const TEAMS_MAX: usize = 200;
const COMMANDS_MAX: usize = 1000;
/// The longest text of a URL list, as the server counts it.
const LONG: usize = 1024;
pub const FORBIDDEN: &str = "The server refused: your account may not manage this kind of integration in this team.";
const STALE: &str = "It changed on the server after you opened it. Nothing was changed: open it again and retry.";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Kind {
    #[default]
    Incoming,
    Outgoing,
    Command,
}

#[derive(Clone, Copy)]
pub enum Input {
    Line,
    /// Several lines, one value each.
    Lines,
    Flag,
    /// (value sent, label); the first is the default.
    Choice(&'static [(&'static str, &'static str)]),
    /// A channel's web name, resolved to `channel_id` when sent.
    Channel,
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub input: Input,
    /// The server's longest.
    pub max: usize,
    pub required: bool,
}

const fn f(key: &'static str, label: &'static str, input: Input, max: usize, required: bool) -> Field {
    Field { key, label, input, max, required }
}

const TITLE: Field = f("display_name", "Title", Input::Line, 64, false);
const DESCRIPTION: Field = f("description", "Description", Input::Line, 500, false);
const USERNAME: Field = f("username", "Post as username", Input::Line, 64, false);
const ICON: Field = f("icon_url", "Icon URL", Input::Line, LONG, false);
const INCOMING: [Field; 6] = [TITLE, DESCRIPTION, f("channel", "Channel (web name)", Input::Channel, 64, true), f("channel_locked", "Lock to this channel", Input::Flag, 0, false), USERNAME, ICON];
const OUTGOING: [Field; 9] = [
    TITLE,
    DESCRIPTION,
    f("content_type", "Content type", Input::Choice(&[("application/x-www-form-urlencoded", "application/x-www-form-urlencoded"), ("application/json", "application/json")]), 128, false),
    f("channel", "Channel (public, web name)", Input::Channel, 64, false),
    f("trigger_words", "Trigger words, one per line", Input::Lines, LONG, false),
    f("trigger_when", "Trigger when", Input::Choice(&[("0", "The first word is a trigger word"), ("1", "The first word starts with a trigger word")]), 1, false),
    f("callback_urls", "Callback URLs, one per line", Input::Lines, LONG, true),
    USERNAME,
    ICON,
];
const COMMAND: [Field; 10] = [
    TITLE,
    f("description", "Description", Input::Line, 128, false),
    f("trigger", "Trigger word (without /)", Input::Line, 128, true),
    f("url", "Request URL", Input::Line, LONG, true),
    f("method", "Request method", Input::Choice(&[("P", "POST"), ("G", "GET")]), 1, false),
    f("username", "Response username", Input::Line, 64, false),
    f("icon_url", "Response icon URL", Input::Line, LONG, false),
    f("auto_complete", "Show in autocomplete", Input::Flag, 0, false),
    f("auto_complete_hint", "Autocomplete hint", Input::Line, LONG, false),
    f("auto_complete_desc", "Autocomplete description", Input::Line, LONG, false),
];

impl Kind {
    pub fn from_page(id: &str) -> Option<Kind> {
        match id {
            "incoming_hooks" => Some(Kind::Incoming),
            "outgoing_hooks" => Some(Kind::Outgoing),
            "commands" => Some(Kind::Command),
            _ => None,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Kind::Incoming => "/hooks/incoming",
            Kind::Outgoing => "/hooks/outgoing",
            Kind::Command => "/commands",
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            Kind::Incoming => "incoming webhook",
            Kind::Outgoing => "outgoing webhook",
            Kind::Command => "slash command",
        }
    }

    pub fn fields(self) -> &'static [Field] {
        match self {
            Kind::Incoming => &INCOMING,
            Kind::Outgoing => &OUTGOING,
            Kind::Command => &COMMAND,
        }
    }

    pub fn secret_label(self) -> &'static str {
        if self == Kind::Incoming { "Webhook URL" } else { "Token" }
    }
}

/// A list row. An incoming webhook's `id` is the secret part of its URL: it is never drawn.
#[derive(Clone)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub second: String,
}

pub fn row(kind: Kind, v: &Value) -> Option<Row> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let title = cl(&v["display_name"], 64);
    let (name, second) = match kind {
        Kind::Incoming => (title, cl(&v["description"], 200)),
        Kind::Outgoing => (title, cl(&json!(lines_of(&v["trigger_words"], 100).replace('\n', ", ")), 200)),
        Kind::Command => (format!("/{}", cl(&v["trigger"], 128)), if title.is_empty() { cl(&v["description"], 128) } else { title }),
    };
    Some(Row { id, name: if name.is_empty() { "(no title)".into() } else { name }, second })
}

/// The one open object. `raw` holds its token.
pub struct Detail {
    pub kind: Kind,
    pub row: Row,
    /// `update_at` as shown: a write is refused when the server's differs.
    pub stamp: i64,
    /// It has a channel whose name could not be read (not the same as having none).
    pub channel_unread: bool,
    /// The fields as the form holds them: cleaned text, flags as "true"/"false" (computed once, not per frame).
    pub values: Vec<String>,
    raw: Value,
}

impl Detail {
    pub fn new(kind: Kind, raw: Value, channel: String) -> Option<Detail> {
        let row = row(kind, &raw)?;
        let channel_unread = channel.is_empty() && raw["channel_id"].as_str().is_some_and(|c| !c.is_empty());
        let values = values(kind, &raw, &channel);
        Some(Detail { kind, row, stamp: ms(&raw["update_at"]), channel_unread, values, raw })
    }

    /// The webhook URL (incoming) or the token. Empty when the server sent none.
    pub fn secret(&self, server: &str) -> String {
        match self.kind {
            Kind::Incoming => format!("{}/hooks/{}", server.trim_end_matches('/'), self.row.id),
            _ => self.raw["token"].as_str().filter(|t| safe_id(t).is_ok()).unwrap_or("").to_string(),
        }
    }
}

fn values(kind: Kind, raw: &Value, channel: &str) -> Vec<String> {
    kind.fields()
        .iter()
        .map(|f| {
            let v = &raw[f.key];
            match f.input {
                Input::Channel => channel.to_string(),
                Input::Lines => lines_of(v, f.max),
                Input::Flag => (v.as_bool() == Some(true)).to_string(),
                Input::Choice(c) => {
                    let now = v.as_i64().map_or_else(|| cl(v, 128), |n| n.to_string());
                    if now.is_empty() { c[0].0.to_string() } else { now }
                }
                Input::Line => cl(v, f.max),
            }
        })
        .collect()
}

fn lines_of(v: &Value, max: usize) -> String {
    v.as_array().into_iter().flatten().take(LONG / 2).map(|x| cl(x, max)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}

/// The values of an empty create form.
pub fn blank(kind: Kind) -> Vec<String> {
    kind.fields()
        .iter()
        .map(|f| match f.input {
            Input::Flag => "false".into(),
            Input::Choice(c) => c[0].0.into(),
            _ => String::new(),
        })
        .collect()
}

/// Every required field has something in it (the server does the real checking). An outgoing webhook also needs a channel or a trigger word.
pub fn complete(kind: Kind, values: &[String]) -> bool {
    let at = |key| kind.fields().iter().position(|f| f.key == key).is_some_and(|i| !values[i].trim().is_empty());
    kind.fields().iter().zip(values).all(|(f, v)| !f.required || !v.trim().is_empty()) && (kind != Kind::Outgoing || at("channel") || at("trigger_words"))
}

/// The JSON of one typed value (the channel is resolved separately).
fn typed(input: Input, key: &str, v: &str) -> Value {
    match input {
        Input::Lines => json!(v.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>()),
        Input::Flag => json!(v == "true"),
        _ if key == "trigger_when" => json!(v.parse::<i64>().unwrap_or(0)),
        _ => json!(v.trim()),
    }
}

/// Lays the sent fields over `body` (the object as just read, so that what the app does not know is kept). `channel_id`: the resolved channel.
fn overlay(kind: Kind, body: &mut Value, values: &[(&'static str, String)], channel_id: Option<String>) {
    if !body.is_object() {
        *body = Value::Object(Map::new());
    }
    for (key, v) in values {
        match kind.fields().iter().find(|f| f.key == *key) {
            Some(Field { input: Input::Channel, .. }) => {}
            Some(f) => body[*key] = typed(f.input, key, v),
            None => {}
        }
    }
    if let Some(c) = channel_id {
        body["channel_id"] = json!(c);
    }
}

pub enum Write {
    Create { kind: Kind, team: String, values: Vec<(&'static str, String)> },
    /// Changed fields only.
    Update { kind: Kind, id: String, stamp: i64, values: Vec<(&'static str, String)> },
    Regenerate { kind: Kind, id: String, stamp: i64 },
    Delete { kind: Kind, id: String, stamp: i64 },
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub kind: Kind,
    pub team: String,
    /// Unused (the server has no search for these): the shared pager wants a term.
    pub term: String,
    pub page: u32,
}

pub enum Req {
    Teams,
    List(Query),
    Detail(Kind, String),
    Write(Box<Write>),
}

pub enum Ans {
    Teams(Vec<(String, String)>),
    List { rows: Vec<Row>, more: bool },
    Detail(Box<Detail>),
    /// A change the server accepted: what was done and the object as read back (none after a delete, or if the read failed).
    Wrote { done: &'static str, detail: Option<Box<Detail>> },
    /// The change was sent but no usable answer came back: it may or may not have been made.
    Unsure(String),
}

fn list_path(q: &Query) -> Result<String, String> {
    let team = safe_id(&q.team).map_err(|e| e.to_string())?;
    let (path, page) = (q.kind.path(), q.page);
    Ok(match q.kind {
        Kind::Incoming => format!("{path}?team_id={team}&page={page}&per_page={PER_PAGE}&include_total_count=true"),
        Kind::Outgoing => format!("{path}?team_id={team}&page={page}&per_page={PER_PAGE}"),
        Kind::Command => format!("{path}?team_id={team}&custom_only=true"),
    })
}

fn list_ans(q: &Query, v: &Value) -> Ans {
    let one = |v: &Value| row(q.kind, v);
    let (rows, more) = match q.kind {
        Kind::Command => (v.as_array().into_iter().flatten().filter_map(one).take(COMMANDS_MAX).collect(), false),
        _ => page_of(v, "incoming_webhooks", q.page, PER_PAGE, one),
    };
    Ans::List { rows, more }
}

pub(super) fn teams_of(v: &Value) -> Vec<(String, String)> {
    let one = |t: &Value| {
        let id = safe_id(t["id"].as_str()?).ok()?.to_string();
        let name = cl(&t["display_name"], 64);
        (ms(&t["delete_at"]) == 0).then(|| (id, if name.is_empty() { cl(&t["name"], 64) } else { name }))
    };
    v.as_array().into_iter().flatten().filter_map(one).take(TEAMS_MAX).collect()
}

fn read(c: &Client, kind: Kind, id: &str) -> Result<Box<Detail>, String> {
    let id = safe_id(id).map_err(|e| e.to_string())?;
    let raw = c.get_value(&format!("{}/{id}", kind.path())).map_err(|e| friendly(&e.to_string(), FORBIDDEN))?;
    // best effort: the name of a private channel I am not in may be refused
    let channel = raw["channel_id"].as_str().and_then(|c| safe_id(c).ok()).and_then(|ch| c.get_value(&format!("/channels/{ch}")).ok()).map_or_else(String::new, |v| cl(&v["name"], 64));
    Detail::new(kind, raw, channel).map(Box::new).ok_or_else(|| "the server sent something without a valid id".to_string())
}

/// The channel's id for the web name in `values` (`None`: the channel is not being changed; `Some("")`: cleared).
fn channel_id(c: &Client, team: &str, values: &[(&'static str, String)]) -> Result<Option<String>, String> {
    let Some((_, name)) = values.iter().find(|(k, _)| *k == "channel") else { return Ok(None) };
    let name = name.trim().trim_start_matches('~');
    if name.is_empty() {
        return Ok(Some(String::new()));
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err("A channel's web name has letters, digits, - and _ only. Nothing was sent.".into());
    }
    let team = safe_id(team).map_err(|e| e.to_string())?;
    let v = c.get_value(&format!("/teams/{team}/channels/name/{name}")).map_err(|e| format!("Channel {name}: {e}"))?;
    let id = v["id"].as_str().and_then(|i| safe_id(i).ok()).ok_or("the server sent a channel without a valid id")?;
    Ok(Some(id.to_string()))
}

/// The object as it is now, refused if it is not the one that was shown.
fn fresh(c: &Client, kind: Kind, id: &str, stamp: i64) -> Result<Value, String> {
    let v = c.get_value(&format!("{}/{id}", kind.path())).map_err(|e| e.to_string())?;
    if v["id"].as_str() != Some(id) || ms(&v["update_at"]) != stamp { Err(STALE.into()) } else { Ok(v) }
}

/// No answer from the server (or a gateway that gave up waiting for it): the request may have been carried out all the same.
pub(super) fn no_answer(e: &(dyn std::error::Error + 'static)) -> bool {
    e.is::<ureq::Error>() || ["502", "504"].iter().any(|s| e.to_string().starts_with(s))
}

/// Each change is sent at most once.
fn write(c: &Client, w: Write) -> Result<Ans, String> {
    let e = |x: Box<dyn std::error::Error>| x.to_string();
    // `Err(Ok(..))`: sent, outcome unknown. `Err(Err(..))`: the server refused.
    let send = |method: &str, path: &str, body: Option<Value>| c.raw(method, path, body).map_err(|x| if no_answer(x.as_ref()) { Ok(Ans::Unsure(x.to_string())) } else { Err(x.to_string()) });
    macro_rules! sent {
        ($r:expr) => {
            match $r {
                Ok(v) => v,
                Err(end) => return end,
            }
        };
    }
    let (kind, id, done) = match w {
        Write::Create { kind, team, values } => {
            let team = safe_id(&team).map_err(e)?.to_string();
            let mut body = json!({"team_id": team});
            overlay(kind, &mut body, &values, channel_id(c, &team, &values)?);
            let made = sent!(send("POST", kind.path(), Some(body)));
            let detail = made["id"].as_str().and_then(|i| read(c, kind, i).ok());
            return Ok(Ans::Wrote { done: "Created.", detail });
        }
        Write::Update { kind, id, stamp, values } => {
            safe_id(&id).map_err(e)?;
            // the whole object goes back (the server replaces it): an outgoing webhook's token would be lost without it
            let mut body = fresh(c, kind, &id, stamp)?;
            let channel = channel_id(c, body["team_id"].as_str().unwrap_or(""), &values)?;
            overlay(kind, &mut body, &values, channel);
            sent!(send("PUT", &format!("{}/{id}", kind.path()), Some(body)));
            (kind, id, "Saved.")
        }
        Write::Regenerate { kind, id, stamp } => {
            safe_id(&id).map_err(e)?;
            fresh(c, kind, &id, stamp)?;
            match kind {
                Kind::Outgoing => sent!(send("POST", &format!("/hooks/outgoing/{id}/regen_token"), None)),
                Kind::Command => sent!(send("PUT", &format!("/commands/{id}/regen_token"), None)),
                Kind::Incoming => return Err("An incoming webhook has no token to regenerate.".into()),
            };
            (kind, id, "Token regenerated. The old one no longer works.")
        }
        Write::Delete { kind, id, stamp } => {
            safe_id(&id).map_err(e)?;
            fresh(c, kind, &id, stamp)?;
            sent!(send("DELETE", &format!("{}/{id}", kind.path()), None));
            return Ok(Ans::Wrote { done: "Deleted.", detail: None });
        }
    };
    let detail = read(c, kind, &id).ok();
    Ok(Ans::Wrote { done, detail })
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        // every team for those who may list them, else my own
        Req::Teams => c.get_value(&format!("/teams?page=0&per_page={TEAMS_MAX}")).or_else(|_| c.get_value("/users/me/teams")).map(|v| Ans::Teams(teams_of(&v))).map_err(err),
        Req::List(q) => Ok(list_ans(&q, &c.get_value(&list_path(&q)?).map_err(err)?)),
        Req::Detail(kind, id) => read(c, kind, &id).map(Ans::Detail),
        Req::Write(w) => write(c, *w),
    }
}

/// Fixture answers for the screenshot harness (demo mode sends nothing).
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    let sample = |kind: Kind, id: &str| {
        json!({"id": id, "team_id": "teamdemo", "update_at": 1, "display_name": "Build notices", "description": "Posts from the build server", "channel_id": "c1",
            "token": "demotoken", "trigger": "deploy", "trigger_words": ["build", "deploy"], "callback_urls": ["https://ci.example.com/hook"], "url": "https://ci.example.com/cmd",
            "method": "P", "auto_complete": kind == Kind::Command})
    };
    match req {
        Req::Teams => Ok(Ans::Teams(vec![("teamdemo".into(), "Engineering".into())])),
        Req::List(q) => Ok(list_ans(q, &json!([sample(q.kind, "demo1")]))),
        Req::Detail(kind, id) => Detail::new(*kind, sample(*kind, id), "town-square".into()).map(|d| Ans::Detail(Box::new(d))).ok_or_else(|| "bad id".into()),
        Req::Write(_) => Err("Demo mode: nothing was sent.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(kind: Kind, page: u32) -> Query {
        Query { kind, team: "t1".into(), page, ..Default::default() }
    }

    #[test]
    fn list_paths_and_bad_team() {
        assert_eq!(list_path(&q(Kind::Incoming, 1)).unwrap(), "/hooks/incoming?team_id=t1&page=1&per_page=50&include_total_count=true");
        assert_eq!(list_path(&q(Kind::Outgoing, 0)).unwrap(), "/hooks/outgoing?team_id=t1&page=0&per_page=50");
        assert_eq!(list_path(&q(Kind::Command, 3)).unwrap(), "/commands?team_id=t1&custom_only=true");
        assert!(list_path(&Query { team: "../x".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn rows_are_cleaned_and_never_hold_a_token() {
        let v = json!({"id": "abc", "display_name": "A\u{202e}b\nc", "trigger_words": ["x", "y"], "token": "SECRETTOKEN", "trigger": "go"});
        for kind in [Kind::Incoming, Kind::Outgoing, Kind::Command] {
            let r = row(kind, &v).unwrap();
            assert!(!format!("{}{}", r.name, r.second).contains("SECRET"));
            assert!(!r.name.contains('\u{202e}') && !r.name.contains('\n'));
        }
        assert_eq!(row(Kind::Outgoing, &v).unwrap().second, "x, y");
        assert_eq!(row(Kind::Command, &v).unwrap().name, "/go");
        assert_eq!(row(Kind::Incoming, &json!({"id": "a"})).unwrap().name, "(no title)");
        assert!(row(Kind::Incoming, &json!({"id": "../x"})).is_none() && row(Kind::Incoming, &json!([1])).is_none());
        let many = json!({"incoming_webhooks": [{"id": "a"}], "total_count": 120});
        assert!(matches!(list_ans(&q(Kind::Incoming, 0), &many), Ans::List { more: true, .. }));
    }

    #[test]
    fn the_secret_is_the_url_or_the_token() {
        let d = Detail::new(Kind::Incoming, json!({"id": "hook1"}), String::new()).unwrap();
        assert_eq!(d.secret("https://chat.example.com/"), "https://chat.example.com/hooks/hook1");
        let d = Detail::new(Kind::Command, json!({"id": "c1", "token": "tok1"}), String::new()).unwrap();
        assert_eq!(d.secret("https://x"), "tok1");
        let d = Detail::new(Kind::Outgoing, json!({"id": "o1", "token": "a\nb"}), String::new()).unwrap();
        assert_eq!(d.secret("https://x"), "", "a token of an odd shape is not shown or copied");
    }

    #[test]
    fn an_update_keeps_what_it_does_not_change() {
        let mut body = json!({"id": "o1", "token": "tok", "channel_id": "c1", "username": "bot", "trigger_when": 0, "props": {"k": 1}});
        overlay(Kind::Outgoing, &mut body, &[("trigger_words", " a \n\n b ".into()), ("trigger_when", "1".into()), ("channel", "town".into())], Some("c2".into()));
        assert_eq!(body, json!({"id": "o1", "token": "tok", "channel_id": "c2", "username": "bot", "trigger_when": 1, "props": {"k": 1}, "trigger_words": ["a", "b"]}));
        let mut body = json!({"team_id": "t"});
        overlay(Kind::Command, &mut body, &[("auto_complete", "true".into()), ("method", "G".into()), ("nonsense", "x".into())], None);
        assert_eq!(body, json!({"team_id": "t", "auto_complete": true, "method": "G"}));
    }

    #[test]
    fn form_values_and_required_fields() {
        for kind in [Kind::Incoming, Kind::Outgoing, Kind::Command] {
            assert!(!complete(kind, &blank(kind)));
            let d = Detail::new(kind, json!({"id": "a"}), String::new()).unwrap();
            assert_eq!(d.values, blank(kind), "an empty object reads as an empty form");
        }
        let mut v = blank(Kind::Outgoing);
        v[6] = "https://x".into();
        assert!(!complete(Kind::Outgoing, &v), "needs a channel or a trigger word too");
        v[4] = "go".into();
        assert!(complete(Kind::Outgoing, &v));
        assert_eq!(typed(Input::Lines, "trigger_words", "\n "), json!([]));
    }

    #[test]
    fn only_a_missing_answer_leaves_the_outcome_unknown() {
        let lost: Box<dyn std::error::Error> = Box::new(ureq::Error::ConnectionFailed);
        assert!(no_answer(lost.as_ref()));
        for (said, unknown) in [("504 Gateway Timeout: x", true), ("502 Bad Gateway: x", true), ("400 Bad Request: x", false), ("403 Forbidden: x", false), ("500 Internal Server Error: x", false)] {
            let e: Box<dyn std::error::Error> = said.into();
            assert_eq!(no_answer(e.as_ref()), unknown, "{said}");
        }
    }

    #[test]
    fn an_unreadable_channel_is_not_the_same_as_none() {
        let d = |v: Value| Detail::new(Kind::Incoming, v, String::new()).unwrap();
        assert!(d(json!({"id": "a", "channel_id": "c1"})).channel_unread);
        assert!(!d(json!({"id": "a", "channel_id": ""})).channel_unread);
    }

    #[test]
    fn teams_skip_archived_and_bad_ids() {
        let v = json!([{"id": "a", "display_name": "A"}, {"id": "b", "delete_at": 3}, {"id": "../c"}, {"id": "d", "name": "dee"}]);
        assert_eq!(teams_of(&v), [("a".to_string(), "A".to_string()), ("d".to_string(), "dee".to_string())]);
    }
}
