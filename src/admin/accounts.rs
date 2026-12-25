// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Creating a user, signing everyone out, and bot accounts (spec 060): the requests and what is kept of the answers. The page is
//! `accounts_ui.rs`. A new token or password is a secret: nothing here is `Debug`, stored or logged. Server data is hostile.
//! Endpoints and permissions were read in the server source (`channels/api4/user.go`, `bot.go`). Only a system administrator's
//! `POST /users` creates an account directly (anyone else goes through public signup), and only `manage_system` may revoke everyone.
use super::actions::Secret;
pub use super::crud::Query;
use super::crud;
use super::list::{PER_PAGE, cl, friendly, ms};
use crate::api::{Client, may_have_happened, safe_id};
use serde_json::{Value, json};

pub const FORBIDDEN: &str = "The server refused: your account may not do this.";
const STALE: &str = "This bot changed on the server after you opened it. Nothing was changed: open it again and retry.";

#[derive(Clone, PartialEq, Eq)]
pub struct Bot {
    /// The bot's user id.
    pub id: String,
    pub username: String,
    pub name: String,
    pub description: String,
    pub off: bool,
    /// `update_at` as shown: a change is refused when the server's differs.
    pub stamp: i64,
}

pub fn bot(v: &Value) -> Option<Bot> {
    let id = safe_id(v["user_id"].as_str()?).ok()?.to_string();
    Some(Bot { id, username: cl(&v["username"], 64), name: cl(&v["display_name"], 64), description: cl(&v["description"], 1024), off: ms(&v["delete_at"]) > 0, stamp: ms(&v["update_at"]) })
}

pub enum Write {
    CreateUser { email: String, username: String, first: String, last: String, password: Secret },
    RevokeEveryone,
    /// (`username`, `display_name`, `description`), the fields given.
    CreateBot(Vec<(&'static str, String)>),
    /// Changed fields only.
    PatchBot { id: String, stamp: i64, values: Vec<(&'static str, String)> },
    SetBot { id: String, stamp: i64, on: bool },
    NewToken { id: String, description: String },
}

pub type Req = crud::Req<Write>;

pub enum Ans {
    List { rows: Vec<Bot>, more: bool },
    Detail(Box<Bot>),
    /// A change the server accepted: what was done, the bot as read back, and a new token (this once).
    Wrote { done: &'static str, bot: Option<Box<Bot>>, token: Option<Secret> },
    /// Sent, but no usable answer: it may or may not have been done.
    Unsure(String),
}

impl From<Ans> for crud::Ans<Bot> {
    fn from(a: Ans) -> Self {
        match a {
            Ans::List { rows, more } => Self::List { rows, more },
            Ans::Detail(b) => Self::Detail(b),
            Ans::Wrote { done, bot, token } => Self::Wrote { done, row: bot, secret: token },
            Ans::Unsure(e) => Self::Unsure(e),
        }
    }
}

/// A failure in words, keeping the server's reason for a refusal (bot creation switched off, for example).
pub fn refusal(e: &str) -> String {
    if e.starts_with("403") { format!("{FORBIDDEN} ({})", cl(&json!(e), 200)) } else { friendly(e, FORBIDDEN) }
}

fn object(values: &[(&'static str, String)]) -> Value {
    Value::Object(values.iter().map(|(k, v)| (k.to_string(), json!(v.trim()))).collect())
}

/// The one request of a change: (method, path, body).
fn request(w: &Write) -> Result<(&'static str, String, Option<Value>), String> {
    let id = |i: &str| safe_id(i).map(str::to_string).map_err(|e| e.to_string());
    Ok(match w {
        Write::CreateUser { email, username, first, last, password } => ("POST", "/users".into(), Some(json!({"email": email.trim(), "username": username.trim(), "first_name": first.trim(), "last_name": last.trim(), "password": password.0, "email_verified": true}))),
        Write::RevokeEveryone => ("POST", "/users/sessions/revoke/all".into(), None),
        Write::CreateBot(values) => ("POST", "/bots".into(), Some(object(values))),
        Write::PatchBot { id: i, values, .. } => ("PUT", format!("/bots/{}", id(i)?), Some(object(values))),
        Write::SetBot { id: i, on, .. } => ("POST", format!("/bots/{}/{}", id(i)?, if *on { "enable" } else { "disable" }), None),
        Write::NewToken { id: i, description } => ("POST", format!("/users/{}/tokens", id(i)?), Some(json!({"description": description.trim()}))),
    })
}

fn read(c: &Client, id: &str) -> Result<Box<Bot>, String> {
    let id = safe_id(id).map_err(|e| e.to_string())?;
    let v = c.get_value(&format!("/bots/{id}?include_deleted=true")).map_err(|e| refusal(&e.to_string()))?;
    bot(&v).map(Box::new).ok_or_else(|| "the server sent a bot without a valid id".to_string())
}

/// Each change is sent at most once.
fn write(c: &Client, w: Write) -> Result<Ans, String> {
    let (done, mut id) = match &w {
        Write::CreateUser { .. } => ("User created.", None),
        Write::RevokeEveryone => ("All sessions revoked. You are signed out too.", None),
        Write::CreateBot(_) => ("Bot created.", None),
        Write::PatchBot { id, .. } => ("Saved.", Some(id.clone())),
        Write::SetBot { id, on, .. } => (if *on { "Bot enabled." } else { "Bot disabled." }, Some(id.clone())),
        Write::NewToken { id, .. } => ("Token created.", Some(id.clone())),
    };
    if let Write::PatchBot { id, stamp, .. } | Write::SetBot { id, stamp, .. } = &w
        && read(c, id)?.stamp != *stamp
    {
        return Err(STALE.into());
    }
    let (method, path, body) = request(&w)?;
    let answer = match c.raw(method, &path, body) {
        Ok(v) => v,
        Err(e) if may_have_happened(e.as_ref()) => return Ok(Ans::Unsure(e.to_string())),
        Err(e) => return Err(e.to_string()),
    };
    let mut token = None;
    match w {
        Write::CreateBot(_) => id = answer["user_id"].as_str().map(str::to_string),
        Write::NewToken { .. } => {
            let t = answer["token"].as_str().filter(|t| safe_id(t).is_ok()).ok_or("The server made a token but did not send a usable one. Revoke it in the web console.")?;
            token = Some(Secret(t.to_string()));
        }
        _ => {}
    }
    Ok(Ans::Wrote { done, bot: id.and_then(|i| read(c, &i).ok()), token })
}

fn list_path(q: &Query) -> String {
    format!("/bots?page={}&per_page={PER_PAGE}&include_deleted=true", q.page)
}

fn list_ans(v: &Value) -> Ans {
    let more = v.as_array().is_some_and(|a| a.len() >= PER_PAGE);
    Ans::List { rows: v.as_array().into_iter().flatten().filter_map(bot).take(PER_PAGE).collect(), more }
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    match req {
        Req::List(q) => Ok(list_ans(&c.get_value(&list_path(&q)).map_err(|e| refusal(&e.to_string()))?)),
        Req::Detail(id) => read(c, &id).map(Ans::Detail),
        Req::Write(w) => write(c, *w),
    }
}

/// Fixture answers for the screenshot harness (demo mode sends nothing).
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    let sample = json!({"user_id": "bot1", "username": "buildbot", "display_name": "Build bot", "description": "Posts build results", "update_at": 1});
    match req {
        Req::List(_) => Ok(list_ans(&json!([sample]))),
        Req::Detail(_) => bot(&sample).map(|b| Ans::Detail(Box::new(b))).ok_or_else(|| "bad id".into()),
        Req::Write(_) => Err("Demo mode: nothing was sent.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(w: Write) -> String {
        let (m, p, b) = request(&w).unwrap();
        format!("{m} {p} {}", b.unwrap_or(Value::Null))
    }

    #[test]
    fn the_requests_match_the_server() {
        let user = Write::CreateUser { email: " a@b.c ".into(), username: "al".into(), first: "A".into(), last: String::new(), password: Secret("pw".into()) };
        assert_eq!(line(user), r#"POST /users {"email":"a@b.c","email_verified":true,"first_name":"A","last_name":"","password":"pw","username":"al"}"#);
        assert_eq!(line(Write::RevokeEveryone), "POST /users/sessions/revoke/all null");
        assert_eq!(line(Write::CreateBot(vec![("username", "bb".into())])), r#"POST /bots {"username":"bb"}"#);
        assert_eq!(line(Write::PatchBot { id: "b1".into(), stamp: 1, values: vec![("description", "d".into())] }), r#"PUT /bots/b1 {"description":"d"}"#);
        assert_eq!(line(Write::SetBot { id: "b1".into(), stamp: 1, on: false }), "POST /bots/b1/disable null");
        assert_eq!(line(Write::SetBot { id: "b1".into(), stamp: 1, on: true }), "POST /bots/b1/enable null");
        assert_eq!(line(Write::NewToken { id: "b1".into(), description: "ci".into() }), r#"POST /users/b1/tokens {"description":"ci"}"#);
        assert!(request(&Write::SetBot { id: "../x".into(), stamp: 1, on: true }).is_err());
    }

    #[test]
    fn a_refusal_keeps_the_servers_reason() {
        let m = refusal("403 Forbidden: Bot creation has been disabled.");
        assert!(m.contains(FORBIDDEN) && m.contains("Bot creation has been disabled"), "{m}");
    }

    #[test]
    fn bots_are_cleaned_and_need_a_valid_id() {
        let b = bot(&json!({"user_id": "b1", "username": "a\u{202e}b", "delete_at": 4, "update_at": 9})).unwrap();
        assert_eq!((b.username.as_str(), b.off, b.stamp), ("ab", true, 9));
        assert!(bot(&json!({"user_id": "../x"})).is_none() && bot(&json!({})).is_none());
        assert_eq!(list_path(&Query { page: 2, ..Default::default() }), "/bots?page=2&per_page=50&include_deleted=true");
    }
}
