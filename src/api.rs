use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::HashMap, error::Error, time::Duration};
use tungstenite::Message;

type R<T> = Result<T, Box<dyn Error>>;

#[derive(Deserialize, Clone, Debug)]
pub struct Team {
    pub id: String,
    pub display_name: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Channel {
    pub id: String,
    pub display_name: String,
    pub name: String,
    /// "O" public, "P" private, "D" direct, "G" group
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub total_msg_count: i64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Member {
    pub channel_id: String,
    pub msg_count: i64,
    pub mention_count: i64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Me {
    pub id: String,
    pub username: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Post {
    pub id: String,
    pub user_id: String,
    pub channel_id: String,
    pub message: String,
    #[serde(default)]
    pub create_at: i64,
}

#[derive(Deserialize)]
struct PostList {
    order: Vec<String>,
    posts: HashMap<String, Post>,
}

/// The server sends `order` newest-first; the UI wants oldest-first.
pub fn oldest_first(body: &str) -> R<Vec<Post>> {
    let mut l: PostList = serde_json::from_str(body)?;
    Ok(l.order.iter().rev().filter_map(|id| l.posts.remove(id)).collect())
}

#[derive(Clone)]
pub struct Client {
    base: String,
    token: String,
    agent: ureq::Agent,
}

impl Client {
    pub fn login(url: &str, user: &str, pass: &str, mfa: &str) -> R<Self> {
        let mut base = url.trim().trim_end_matches('/').to_string();
        if !base.contains("://") {
            base = format!("https://{base}");
        }
        let agent = ureq::Agent::new_with_defaults();
        let mut resp = agent
            .post(format!("{base}/api/v4/users/login"))
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(json!({"login_id": user, "password": pass, "token": mfa.trim()}))?;
        if !resp.status().is_success() {
            // Mattermost explains failures in a JSON body: {"id": "...", "message": "..."}
            let v: Value = resp.body_mut().read_json().unwrap_or_default();
            return Err(format!("{}: {} ({})", resp.status(), v["message"].as_str().unwrap_or("login failed"), v["id"].as_str().unwrap_or("?")).into());
        }
        let token = resp.headers().get("Token").ok_or("no token in login response")?.to_str()?.to_string();
        Ok(Self { base, token, agent })
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        let mut r = self.agent.get(format!("{}/api/v4{path}", self.base)).header("Authorization", format!("Bearer {}", self.token)).call()?;
        Ok(r.body_mut().read_json()?)
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> R<T> {
        let mut r = self.agent.post(format!("{}/api/v4{path}", self.base)).header("Authorization", format!("Bearer {}", self.token)).send_json(body)?;
        Ok(r.body_mut().read_json()?)
    }

    /// Per-channel read state for one team: how many messages I've seen and how many mentioned me.
    pub fn members(&self, team: &str) -> R<Vec<Member>> {
        self.get(&format!("/users/me/teams/{team}/channels/members"))
    }

    pub fn mark_read(&self, channel: &str) -> R<()> {
        let _: Value = self.post("/channels/members/me/view", json!({"channel_id": channel}))?;
        Ok(())
    }

    pub fn search_users(&self, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term}))
    }

    /// Opens (creating if needed) my direct channel with `other`.
    pub fn direct(&self, other: &str) -> R<Channel> {
        self.post("/channels/direct", json!([self.me()?.id, other]))
    }

    pub fn me(&self) -> R<Me> {
        self.get("/users/me")
    }

    pub fn teams(&self) -> R<Vec<Team>> {
        self.get("/users/me/teams")
    }

    pub fn channels(&self, team: &str) -> R<Vec<Channel>> {
        self.get(&format!("/users/me/teams/{team}/channels"))
    }

    pub fn posts(&self, channel: &str) -> R<Vec<Post>> {
        let mut r = self.agent.get(format!("{}/api/v4/channels/{channel}/posts?per_page=60", self.base)).header("Authorization", format!("Bearer {}", self.token)).call()?;
        oldest_first(&r.body_mut().read_to_string()?)
    }

    pub fn username(&self, id: &str) -> R<String> {
        let v: Value = self.get(&format!("/users/{id}"))?;
        Ok(v["username"].as_str().unwrap_or(id).to_string())
    }

    pub fn send(&self, channel: &str, message: &str) -> R<()> {
        self.agent
            .post(format!("{}/api/v4/posts", self.base))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(json!({"channel_id": channel, "message": message}))?;
        Ok(())
    }
}

/// Blocks forever, reconnecting every 3s. shortcut: no resync of posts missed while offline, reselect the channel to refresh.
pub fn ws_loop(c: Client, mut on_post: impl FnMut(Post)) {
    let url = format!("{}/api/v4/websocket", c.base.replacen("http", "ws", 1));
    loop {
        let _ = ws_once(&c, &url, &mut on_post);
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn ws_once(c: &Client, url: &str, on_post: &mut impl FnMut(Post)) -> R<()> {
    let (mut ws, _) = tungstenite::connect(url)?;
    ws.send(Message::text(json!({"seq": 1, "action": "authentication_challenge", "data": {"token": c.token}}).to_string()))?;
    loop {
        if let Message::Text(t) = ws.read()? {
            let v: Value = serde_json::from_str(&t)?;
            if v["event"] == "posted" {
                if let Some(s) = v["data"]["post"].as_str() {
                    on_post(serde_json::from_str(s)?);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn posts_come_out_oldest_first() {
        let body = r#"{"order":["b","a"],"posts":{
            "a":{"id":"a","user_id":"u","channel_id":"c","message":"first","create_at":1},
            "b":{"id":"b","user_id":"u","channel_id":"c","message":"second"}}}"#;
        let p = super::oldest_first(body).unwrap();
        assert_eq!(p.iter().map(|p| p.message.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    }
}
