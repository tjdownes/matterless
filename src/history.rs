// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Earlier versions of a message I edited (the "(edited)" marker), and whether my roles let me change or remove other people's messages.
//! This only decides what is drawn; the server decides what is allowed.

use super::*;
use crate::api::{Client, safe_id};
use serde_json::{Value, json};

/// Most versions shown (the newest ones) and most characters of each (the server's own message limit).
const VERSIONS_MAX: usize = 50;
const TEXT_MAX: usize = 16_383;
/// My rights in a channel are asked again when it is opened this long after the last time.
const RIGHTS_FRESH: f64 = 300.0;

/// What I may do with other people's messages in one channel, and with the channel itself (`details`).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rights {
    /// An answer arrived (false while asking, or when it failed).
    pub known: bool,
    pub edit: bool,
    pub delete: bool,
    pub rename_public: bool,
    pub rename_private: bool,
    pub to_private: bool,
    pub to_public: bool,
    pub member_roles: bool,
    /// What I may do with bookmarks in a public and in a private channel (`bookmarks::ADD` and friends).
    pub bm_public: u8,
    pub bm_private: u8,
    /// Guests may not manage the bookmarks of a conversation.
    pub guest: bool,
}

/// Whether one of the roles (the answer of `POST /roles/names`) holds the permission.
pub fn allows(roles: &Value, permission: &str) -> bool {
    roles.as_array().into_iter().flatten().any(|r| r["permissions"].as_array().is_some_and(|p| p.iter().any(|x| x.as_str() == Some(permission))))
}

/// From the answer of `POST /roles/names`.
fn rights_of(roles: &Value) -> Rights {
    let has = |want: &str| allows(roles, want);
    let bm = |kind: &str| [("add", bookmarks::ADD), ("edit", bookmarks::EDIT), ("delete", bookmarks::DELETE), ("order", bookmarks::ORDER)].iter().filter(|(a, _)| has(&format!("{a}_bookmark_{kind}_channel"))).map(|(_, bit)| bit).sum();
    Rights {
        known: true,
        bm_public: bm("public"),
        bm_private: bm("private"),
        guest: false,
        edit: has("edit_others_posts"),
        delete: has("delete_others_posts"),
        rename_public: has("manage_public_channel_properties"),
        rename_private: has("manage_private_channel_properties"),
        to_private: has("convert_public_channel_to_private"),
        to_public: has("convert_private_channel_to_public"),
        member_roles: has("manage_channel_roles"),
    }
}

/// My system, team and channel roles together, as the server adds them up. Runs on a worker thread.
/// `team` is "" for a direct or group message.
pub fn load_rights(c: &Client, team: &str, channel: &str) -> Result<Rights, String> {
    let channel = safe_id(channel).map_err(|e| e.to_string())?;
    let mine = member(c.get_value(&format!("/channels/{channel}/members/me")).map_err(|e| e.to_string()))?;
    let (mine, roles) = my_permissions(c, team, &mine.map(|m| admin::role_names(m["roles"].as_str().unwrap_or(""))).unwrap_or_default())?;
    if mine.is_empty() {
        return Ok(Rights::default());
    }
    Ok(Rights { guest: mine.iter().any(|r| r == "system_guest"), ..rights_of(&roles) })
}

/// Someone may look into a channel or team without being a member; any other failure must not pass for "no rights".
fn member(answer: Result<Value, String>) -> Result<Option<Value>, String> {
    match answer {
        Err(e) if matches!(crate::api::status(&e), Some(403 | 404)) => Ok(None),
        other => other.map(Some),
    }
}

/// The names of my system and team roles and of `more` (channel roles), and what they allow: the answer of `POST /roles/names` (`allows`).
/// `team` may be "". Runs on a worker thread.
pub fn my_permissions(c: &Client, team: &str, more: &[String]) -> Result<(Vec<String>, Value), String> {
    let kept = |path: &str| c.roles_kept(path).map_err(|e| e.to_string());
    let mut answers = vec![kept("/users/me")?];
    if !team.is_empty() {
        answers.extend(member(kept(&format!("/teams/{}/members/me", safe_id(team).map_err(|e| e.to_string())?)))?);
    }
    let mut roles: Vec<String> = answers.iter().flat_map(|a| admin::role_names(a["roles"].as_str().unwrap_or(""))).chain(more.iter().cloned()).collect();
    roles.sort();
    roles.dedup();
    let known = if roles.is_empty() { Value::Null } else { c.post_value("/roles/names", json!(roles)).map_err(|e| e.to_string())? };
    Ok((roles, known))
}

/// One earlier text of a message and when it was written.
#[derive(PartialEq, Debug)]
pub struct Version {
    pub at: i64,
    pub text: String,
}

/// The answer of `GET /posts/{id}/edit_history` (old copies of the post, newest first).
fn versions(answer: &Value) -> Vec<Version> {
    let old = answer.as_array().into_iter().flatten().filter(|p| p.is_object()).take(VERSIONS_MAX);
    old.map(|p| {
        let edit = p["edit_at"].as_i64().unwrap_or(0);
        let at = if edit > 0 { edit } else { p["create_at"].as_i64().unwrap_or(0) };
        let message: String = p["message"].as_str().unwrap_or("").chars().take(TEXT_MAX).collect();
        Version { at, text: crate::text::clean(&message).into_owned() }
    })
    .collect()
}

pub fn load_versions(c: &Client, post: &str) -> Result<Vec<Version>, String> {
    let post = safe_id(post).map_err(|e| e.to_string())?;
    c.get_value(&format!("/posts/{post}/edit_history")).map(|v| versions(&v)).map_err(|e| e.to_string())
}

/// The open history window. `seq` tells its answer from that of a window opened earlier.
pub struct History {
    pub post: String,
    seq: u64,
    load: Option<Result<Vec<Version>, String>>,
}

#[derive(Default)]
pub struct HistoryState {
    pub open: Option<History>,
    /// By channel id: when asked, and the last answer. Dropped at sign-out.
    pub rights: std::collections::HashMap<String, (f64, Rights)>,
    /// The number of the newest question about a channel, while its answer is out: they run in a pool, and an older answer may come last.
    rights_out: std::collections::HashMap<String, u64>,
    seq: u64,
}

/// Editing messages: the open editor, and what is kept of others.
#[derive(Default)]
pub struct Edit {
    /// The message being edited: post id, text so far, and whether the box still has to take the focus.
    pub open: std::cell::RefCell<Option<(String, String, bool)>>,
    /// The text of messages with an edit in flight, to put back if the server refuses.
    pub backup: HashMap<String, String>,
    /// Unsaved editor text kept when the channel or team is switched, by post id, offered again when that message is edited.
    pub stash: HashMap<String, String>,
    /// The `edit_at` of a message when its edit began, to tell on return that somebody changed it meanwhile.
    pub seen: HashMap<String, i64>,
    /// The message a confirmation is open about: with a text, "save this over someone's message?"; without, "delete it?".
    pub confirm: Option<(String, Option<String>)>,
}

impl App {
    /// Ask what I may do in the open channel, unless it was asked a moment ago.
    /// Two requests each time (channel membership and role permissions); my user and team roles are kept for the sign-in (`roles_kept`).
    pub(crate) fn load_rights_for(&mut self, id: &str) {
        let Some(c) = self.channels.iter().find(|c| c.id == id) else { return };
        if self.history.rights.get(id).is_some_and(|(at, _)| self.now - at < RIGHTS_FRESH) {
            return;
        }
        if self.my_id().is_empty() {
            return; // its answer could not be matched to me
        }
        let team = if matches!(c.kind.as_str(), "D" | "G") { String::new() } else { self.team_id().unwrap_or("").to_string() };
        let last = self.history.rights.get(id).map_or_else(Rights::default, |(_, r)| *r);
        self.history.rights.insert(id.to_string(), (self.now, last));
        self.history.seq += 1;
        let (seq, user) = (self.history.seq, self.my_id().to_string());
        self.history.rights_out.insert(id.to_string(), seq);
        self.cmd(Cmd::Rights { seq, user, team, channel: id.to_string() });
    }

    pub(crate) fn rights_on_the_way(&self, channel: &str) -> bool {
        self.history.rights_out.contains_key(channel)
    }

    pub(crate) fn on_rights(&mut self, seq: u64, user: String, channel: String, result: Result<Rights, String>) {
        if user != self.my_id() || self.history.rights_out.get(&channel) != Some(&seq) {
            return; // an answer for an account that has signed out, or older than the newest question
        }
        self.history.rights_out.remove(&channel);
        let Some(entry) = self.history.rights.get_mut(&channel) else { return };
        match result {
            Ok(r) => entry.1 = r,
            Err(_) => {
                entry.0 = f64::NEG_INFINITY; // ask again at the next visit
                self.details_rights_failed(&channel);
            }
        }
    }

    pub(crate) fn open_history(&mut self, post: String) {
        self.history.seq += 1;
        let seq = self.history.seq;
        self.history.open = Some(History { post: post.clone(), seq, load: None });
        self.cmd(Cmd::History { seq, post });
    }

    pub(crate) fn on_history(&mut self, seq: u64, result: Result<Vec<Version>, String>) {
        if let Some(h) = self.history.open.as_mut().filter(|h| h.seq == seq) {
            h.load = Some(result);
        }
    }

    pub(crate) fn show_history(&mut self, ui: &mut egui::Ui) {
        let Some(h) = self.history.open.as_ref() else { return };
        let twelve = self.settings.is_12h(&self.lang);
        let out = dialog::Dialog::new("edit_history", "Edit history").subtitle("Earlier versions, newest first").size(dialog::Size::Large).show(ui, |ui, dlg| {
            dlg.body(ui, |ui, area| {
                let note = |ui: &mut egui::Ui, text: &str| drop(ui.label(kit::muted(text)));
                match &h.load {
                    None => note(ui, "Loading…"),
                    Some(Err(e)) if crate::api::status(e) != Some(404) => kit::banner(ui, kit::Tone::Error, &format!("Could not load the history: {}", clean_to(e, 200))),
                    Some(Ok(list)) if !list.is_empty() => {
                        egui::ScrollArea::vertical().id_salt("versions").max_height(area.y).auto_shrink([false, false]).show(ui, |ui| {
                            for (n, v) in list.iter().enumerate() {
                                if n > 0 {
                                    ui.separator();
                                }
                                ui.label(kit::caption(&when(v.at).map(|d| settings::format_date_time(&d, twelve, true)).unwrap_or_default()));
                                if v.text.is_empty() {
                                    note(ui, "(no text)");
                                } else {
                                    ui.add(egui::Label::new(egui::RichText::new(&v.text).color(settings::pal().body)).wrap());
                                }
                            }
                            crate::a11y::reveal(ui);
                        });
                    }
                    _ => note(ui, "No earlier versions are available."),
                }
            });
        });
        if out.close {
            self.history.open = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_come_from_any_of_my_roles_and_nothing_odd() {
        let r = rights_of(&json!([{"permissions": ["create_post"]}, {"permissions": [5, "delete_others_posts"]}]));
        assert_eq!(r, Rights { known: true, delete: true, ..Default::default() });
        assert_eq!(rights_of(&json!([{"permissions": ["edit_others_posts"]}])), Rights { known: true, edit: true, ..Default::default() });
        for odd in [json!(null), json!("edit_others_posts"), json!([{"permissions": "edit_others_posts"}, 1])] {
            assert_eq!(rights_of(&odd), Rights { known: true, ..Default::default() });
        }
    }

    #[test]
    fn my_own_and_a_late_answer_are_told_apart() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(crate::demo::me()), crate::demo::channels());
        let (me, id) = (app.my_id().to_string(), app.channels[0].id.clone());
        app.load_rights_for(&id);
        let yes = Rights { edit: true, delete: true, ..Default::default() };
        let first = app.history.seq;
        app.on_rights(first, "someone-else".into(), id.clone(), Ok(yes));
        assert_eq!(app.history.rights[&id].1, Rights::default(), "an answer for another account is dropped");
        app.on_rights(first, me.clone(), id.clone(), Ok(yes));
        assert_eq!(app.history.rights[&id].1, yes);
        let ask = |app: &mut crate::App| {
            app.history.rights.get_mut(&id).unwrap().0 = f64::NEG_INFINITY;
            app.load_rights_for(&id);
            app.history.seq
        };
        let failed = ask(&mut app);
        app.on_rights(failed, me.clone(), id.clone(), Err("500".into()));
        assert_eq!(app.history.rights[&id].1, yes, "a failed refresh keeps what is known");
        // made an admin, then not: the answers come in the wrong order
        let (admin, member) = (ask(&mut app), ask(&mut app));
        app.on_rights(member, me.clone(), id.clone(), Ok(Rights::default()));
        app.on_rights(admin, me.clone(), id.clone(), Ok(yes));
        assert_eq!(app.history.rights[&id].1, Rights::default(), "the newest wins");
        let (admin, member) = (ask(&mut app), ask(&mut app));
        app.on_rights(admin, me.clone(), id.clone(), Ok(yes));
        assert!(app.history.rights[&id].1 == Rights::default() && app.rights_on_the_way(&id), "nor is it shown on the way");
        app.on_rights(member, me, id.clone(), Ok(Rights::default()));
        assert!(!app.rights_on_the_way(&id));
        app.open_history("p1".into());
        let old = app.history.seq;
        app.history.open = None;
        app.open_history("p2".into());
        app.on_history(old, Ok(Vec::new()));
        assert!(app.history.open.as_ref().is_some_and(|h| h.load.is_none()), "the earlier window's answer is ignored");
    }

    #[test]
    fn saving_over_someone_elses_message_asks_first_and_a_delete_closes_the_windows() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.me = Some(crate::demo::me());
        let me = app.my_id().to_string();
        let post = |id: &str, user: &str| serde_json::from_value::<Post>(json!({"id": id, "user_id": user, "channel_id": "c", "message": "old"})).unwrap();
        app.posts = vec![post("mine", &me), post("theirs", "u-ann")];
        let save = |app: &mut App, id: &str| {
            *app.edit.open.borrow_mut() = Some((id.into(), "new".into(), false));
            let mut fa = FrameActs::default();
            fa.actions.push(post_view::PostAction { edit_save: Some((id.into(), "new".into())), ..Default::default() });
            app.apply_post_actions(&mut fa);
        };
        save(&mut app, "theirs");
        assert_eq!(app.edit.confirm, Some(("theirs".into(), Some("new".into()))));
        assert!(app.edit.open.borrow().is_some(), "the editor waits for the answer");
        assert_eq!(app.posts[1].message, "old");
        app.history.open = Some(History { post: "theirs".into(), seq: 1, load: None });
        app.drop_post("theirs".into(), String::new());
        assert!(app.edit.confirm.is_none() && app.history.open.is_none());
        save(&mut app, "mine");
        assert!(app.edit.confirm.is_none() && app.edit.open.borrow().is_none());
        assert_eq!(app.posts[0].message, "new");
    }

    #[test]
    fn a_failed_question_for_my_rights_is_no_answer() {
        // the first request gets this, the next one is refused
        for status in ["500 Internal Server Error", "403 Forbidden", "200 OK"] {
            let url = crate::api::tests::serve(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{{\"roles\":\"system_user\"}} ").into_bytes());
            assert!(load_rights(&Client::from_token(&url, "t").unwrap(), "", "c1").is_err(), "{status}");
        }
        assert!(load_rights(&Client::from_token("http://127.0.0.1:9", "t").unwrap(), "", "../c").is_err());
    }

    #[test]
    fn an_edit_that_waited_warns_when_the_message_is_newer() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        let post = |edit_at: i64, text: &str| serde_json::from_value::<Post>(json!({"id": "p1", "user_id": "u-ann", "channel_id": "c", "message": text, "edit_at": edit_at})).unwrap();
        for (then, warns) in [(post(0, "old"), false), (post(7, "newer"), true)] {
            app.posts = vec![post(0, "old")];
            app.status.clear();
            app.begin_edit("p1".into(), "old".into());
            app.edit.open.borrow_mut().as_mut().unwrap().1 = "half done".into();
            app.drop_editor(); // another channel, and back
            app.posts = vec![then];
            app.begin_edit("p1".into(), "newer".into());
            assert_eq!(app.edit.open.borrow().as_ref().unwrap().1, "half done");
            assert_eq!(app.status.contains("after you began this edit"), warns, "{}", app.status);
            if warns {
                // away and back once more: it is still based on the old text
                app.drop_editor();
                app.status.clear();
                app.begin_edit("p1".into(), "newer".into());
                assert!(app.status.contains("after you began this edit"));
            }
            *app.edit.open.borrow_mut() = None;
        }
        app.status.clear();
        app.begin_edit("p1".into(), "newer".into());
        assert!(app.status.is_empty(), "a fresh edit starts from the newer text");
    }

    #[test]
    fn deleting_the_first_message_of_a_thread_mentions_its_replies() {
        for (replies, root, want) in [(0, "", ""), (1, "", "Its reply is deleted too."), (4, "", "Its 4 replies are deleted too."), (4, "p0", "")] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut app = crate::demo::app(&ctx, "main");
            app.posts = vec![serde_json::from_value(json!({"id": "p1", "root_id": root, "user_id": "u-ann", "channel_id": "c", "message": "hi", "reply_count": replies})).unwrap()];
            app.edit.confirm = Some(("p1".into(), None));
            let mut shown = String::new();
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.show_post_confirm(ui));
                out.textures_delta.clear();
                shown = format!("{:?}", out.platform_output.accesskit_update);
            }
            assert!(shown.contains("cannot be undone"));
            assert_eq!(shown.contains("deleted too"), !want.is_empty());
            assert!(shown.contains(want), "{replies} {root}");
        }
    }

    #[test]
    fn versions_are_cleaned_capped_and_dated() {
        let v = versions(&json!([{"message": "two\u{202e}", "create_at": 1, "edit_at": 5}, 7, {"message": "one", "create_at": 1, "edit_at": 0}, {}]));
        assert_eq!(v, vec![Version { at: 5, text: "two".into() }, Version { at: 1, text: "one".into() }, Version { at: 0, text: String::new() }]);
        let many: Vec<Value> = (0..VERSIONS_MAX + 5).map(|_| json!({"message": "x".repeat(TEXT_MAX + 5)})).collect();
        let v = versions(&json!(many));
        assert_eq!((v.len(), v[0].text.len()), (VERSIONS_MAX, TEXT_MAX));
        assert!(versions(&json!({"id": "x"})).is_empty());
    }
}
