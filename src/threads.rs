// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Collapsed reply threads (spec 035): the list of threads I follow, follow / unfollow, unread counts. The pure rules are at the top, with
//! tests; the window and handlers are `impl App` blocks (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use serde_json::Value;

/// Most thread rows kept in memory (8 pages of `THREADS_PER_PAGE`).
const ROWS_MAX: usize = 200;
/// A refresh is asked for at most this often (seconds), however many live events arrive.
const REFRESH_EVERY: f64 = 3.0;
/// Most follow states remembered.
const FOLLOW_MAX: usize = 1000;

/// One followed thread, prepared once when the answer arrives (all text is already cleaned).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub channel: String,
    pub author: String,
    pub text: String,
    pub replies: i64,
    pub last_reply_at: i64,
    pub unread: i64,
    pub mentions: i64,
}

/// One answer of `GET .../threads`.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<Row>,
    pub total_unread: i64,
    /// How many threads the server listed (before unusable ones were dropped): a full page means there may be more.
    pub listed: usize,
}

fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0).max(0)
}

/// Read the server's answer leniently: a missing or odd field is 0 or empty, a thread without a usable id or channel is skipped, a deleted
/// root post is skipped. Text is one clean line (`pins::one_line`).
pub fn parse(v: &Value) -> Page {
    let list = v["threads"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rows = list
        .iter()
        .filter_map(|t| {
            let post = &t["post"];
            let id = t["id"].as_str().or_else(|| post["id"].as_str()).filter(|i| safe_id(i).is_ok())?;
            let channel = post["channel_id"].as_str().filter(|c| safe_id(c).is_ok())?;
            if num(&post["delete_at"]) > 0 {
                return None;
            }
            let text = pins::one_line(post["message"].as_str().unwrap_or(""));
            Some(Row {
                id: id.to_string(),
                channel: channel.to_string(),
                author: post["user_id"].as_str().filter(|u| safe_id(u).is_ok()).unwrap_or("").to_string(),
                text: if text.is_empty() { "(no text)".into() } else { text },
                replies: num(&t["reply_count"]),
                last_reply_at: num(&t["last_reply_at"]),
                unread: num(&t["unread_replies"]),
                mentions: num(&t["unread_mentions"]),
            })
        })
        .collect();
    Page { rows, total_unread: num(&v["total_unread_threads"]), listed: list.len() }
}

fn sort_cap(rows: &mut Vec<Row>) {
    rows.sort_by_key(|r| std::cmp::Reverse(r.last_reply_at));
    rows.truncate(ROWS_MAX);
}

/// Add a page of older threads: a thread already listed is replaced by the newer copy; newest activity first; at most `ROWS_MAX`.
pub fn merge_more(rows: &mut Vec<Row>, more: Vec<Row>) {
    rows.retain(|r| !more.iter().any(|m| m.id == r.id));
    rows.extend(more);
    sort_cap(rows);
}

/// The first page again: it replaces the top of the list; when it was full, the older rows already loaded stay below it.
pub fn refresh(old: Vec<Row>, page: Vec<Row>, full: bool) -> Vec<Row> {
    let mut rows = page;
    if full && let Some(oldest) = rows.iter().map(|r| r.last_reply_at).min() {
        let fresh: HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
        rows.extend(old.into_iter().filter(|r| r.last_reply_at < oldest && !fresh.contains(&r.id)));
    }
    sort_cap(&mut rows);
    rows
}

/// A server with collapsed reply threads off answers the list with one of these (400 / 403 / 404 / 501): a feature that is absent, not an error to show.
pub fn unsupported(error: &str) -> bool {
    ["400", "403", "404", "501"].iter().any(|c| error.starts_with(c))
}

/// `GET .../threads/{id}`: whether I follow it. An answer that does not say means yes.
pub fn parse_following(v: &Value) -> bool {
    v["is_following"].as_bool().unwrap_or(true)
}

/// What a thread request was for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Follow(bool),
    Read,
    ReadAll,
}

/// Everything about collapsed reply threads that lives for one team of one session.
#[derive(Default)]
pub struct ThreadsState {
    pub(crate) open: bool,
    rows: Vec<Row>,
    total_unread: i64,
    /// The first answer came (rows may still be empty).
    loaded: bool,
    /// The server does not use collapsed reply threads.
    disabled: bool,
    /// The server's reason the last list request failed.
    error: Option<String>,
    more: bool,
    /// The number of the last list request; an answer with another number is dropped.
    seq: u64,
    busy: bool,
    /// Live events came in: read the first page again (at most every `REFRESH_EVERY` seconds).
    stale: bool,
    last_fetch: f64,
    /// Whether I follow a thread, when known (from the list, a probe or my own click); at most `FOLLOW_MAX` entries.
    follow: HashMap<String, bool>,
    probing: HashSet<String>,
    /// Follow requests in flight (a second click waits for the first answer).
    following: HashSet<String>,
    read_all: bool,
}

impl ThreadsState {
    /// Forget everything but the request counter: it keeps counting, so an answer for an old team or session can never match.
    pub fn reset(&mut self) {
        *self = ThreadsState { seq: self.seq, ..Default::default() };
    }

    /// The unread count for the sidebar (nothing when the feature is absent).
    pub fn badge(&self) -> i64 {
        if self.disabled { 0 } else { self.total_unread }
    }

    /// The Follow / Unfollow button of the open thread: `Some(following)` when it is known and the feature is there.
    pub fn follow_label(&self, root: &str) -> Option<bool> {
        if self.disabled { None } else { self.follow.get(root).copied() }
    }

    fn mark_row_read(&mut self, id: &str) -> bool {
        let Some(r) = self.rows.iter_mut().find(|r| r.id == id && r.unread > 0) else { return false };
        r.unread = 0;
        r.mentions = 0;
        self.total_unread = (self.total_unread - 1).max(0);
        true
    }
}

impl App {
    pub fn threads_modal(&self) -> bool {
        self.threads.open
    }

    /// Ask for the first page (or, with `before`, the next older one). An older request still in flight is dropped when it answers.
    pub fn fetch_threads(&mut self, before: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        t.seq += 1;
        t.busy = true;
        t.stale = false;
        t.last_fetch = self.now;
        let seq = t.seq;
        self.cmd(Cmd::ThreadsList { team, seq, before });
    }

    /// A new team (or the first one after sign-in): forget the old state and read the first page for the badge.
    pub fn threads_switch(&mut self) {
        self.threads.reset();
        self.fetch_threads(String::new());
    }

    /// Once per frame: read the list again after live events, not more than every few seconds.
    pub fn threads_tick(&mut self) {
        let t = &self.threads;
        if !self.logged_in || !t.stale || t.disabled {
            return;
        }
        if t.busy || self.now - t.last_fetch < REFRESH_EVERY {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(1000));
        } else {
            self.fetch_threads(String::new());
        }
    }

    /// A live event says some thread changed (new reply, read elsewhere, follow changed): read the list again soon.
    pub fn threads_stale(&mut self) {
        self.threads.stale = true;
    }

    /// Screenshot scenes: the list as if the server had answered the request just made.
    pub(crate) fn demo_threads(&mut self, page: Page) {
        let (team, seq) = (self.team_id().unwrap_or_default().to_string(), self.threads.seq);
        self.on_threads_list(team, seq, String::new(), Ok(page));
    }

    pub fn open_threads(&mut self) {
        self.threads.open = true;
        self.fetch_threads(String::new());
    }

    pub fn on_threads_list(&mut self, team: String, seq: u64, before: String, result: Result<Page, String>) {
        if self.team_id() != Some(team.as_str()) || self.threads.seq != seq {
            return; // another team, or an older request than the last one
        }
        let t = &mut self.threads;
        t.busy = false;
        t.loaded = true;
        match result {
            Ok(page) => {
                t.disabled = false;
                t.error = None;
                t.more = page.listed >= api::THREADS_PER_PAGE;
                t.total_unread = page.total_unread;
                for r in &page.rows {
                    if !t.following.contains(&r.id) && (t.follow.len() < FOLLOW_MAX || t.follow.contains_key(&r.id)) {
                        t.follow.insert(r.id.clone(), true);
                    }
                }
                let authors: Vec<String> = page.rows.iter().map(|r| r.author.clone()).filter(|a| !a.is_empty()).collect();
                if before.is_empty() {
                    t.rows = refresh(std::mem::take(&mut t.rows), page.rows, t.more);
                } else {
                    merge_more(&mut t.rows, page.rows);
                }
                t.more &= t.rows.len() < ROWS_MAX;
                for id in authors {
                    self.lookup(&id);
                }
            }
            Err(e) if before.is_empty() && t.rows.is_empty() && unsupported(&e) => {
                t.disabled = true;
                t.error = None;
            }
            Err(e) => t.error = Some(clean_to(&e, 200)),
        }
    }

    /// Called whenever the thread panel opens: the thread is now read (if it had unread replies), and whether I follow it is looked up if not known.
    pub fn thread_opened(&mut self, root: &str) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        if self.threads.disabled || safe_id(root).is_err() {
            return;
        }
        if self.threads.mark_row_read(root) {
            self.cmd(Cmd::ThreadRead { team: team.clone(), id: root.to_string(), at: chrono::Utc::now().timestamp_millis() });
        }
        let t = &mut self.threads;
        if !t.follow.contains_key(root) && t.probing.len() < 20 && t.probing.insert(root.to_string()) {
            self.cmd(Cmd::ThreadInfo { team, id: root.to_string() });
        }
    }

    pub fn on_thread_info(&mut self, team: String, id: String, following: Option<bool>) {
        if self.team_id() != Some(team.as_str()) {
            return;
        }
        let t = &mut self.threads;
        t.probing.remove(&id);
        if let Some(f) = following
            && t.follow.len() < FOLLOW_MAX
        {
            t.follow.entry(id).or_insert(f); // my own click, if there was one, is the last word
        }
    }

    /// Follow the thread, or unfollow it. Shown at once, undone if the server refuses.
    pub fn toggle_follow(&mut self, id: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        let Some(now) = t.follow_label(&id) else { return };
        if t.following.contains(&id) || safe_id(&id).is_err() {
            return;
        }
        t.following.insert(id.clone());
        t.follow.insert(id.clone(), !now);
        if now {
            t.mark_row_read(&id); // it leaves the unread count along with the list
            t.rows.retain(|r| r.id != id);
        }
        self.cmd(Cmd::ThreadFollow { team, id, on: !now });
    }

    pub fn read_all_threads(&mut self) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        if t.read_all {
            return;
        }
        t.read_all = true;
        t.total_unread = 0;
        for r in &mut t.rows {
            r.unread = 0;
            r.mentions = 0;
        }
        self.cmd(Cmd::ThreadsReadAll(team));
    }

    pub fn on_thread_done(&mut self, team: String, act: Act, id: String, error: Option<String>) {
        if self.team_id() != Some(team.as_str()) {
            return;
        }
        let t = &mut self.threads;
        match act {
            Act::Follow(_) => {
                t.following.remove(&id);
            }
            Act::ReadAll => t.read_all = false,
            Act::Read => {}
        }
        let what = match act {
            Act::Follow(true) => "follow the thread",
            Act::Follow(false) => "unfollow the thread",
            Act::Read => "mark the thread read",
            Act::ReadAll => "mark the threads read",
        };
        match error {
            Some(e) => {
                if let Act::Follow(on) = act {
                    t.follow.insert(id, !on);
                }
                t.stale = true; // the server's list is the truth
                self.status = format!("Could not {what}: {}", clean_to(&e, 200));
            }
            None if matches!(act, Act::Follow(true)) => t.stale = true, // the thread joins the list
            None => {}
        }
    }

    /// Open a row: its channel, then the thread panel.
    fn open_followed(&mut self, root: String, channel: String) {
        if !self.channels.iter().any(|c| c.id == channel) {
            self.status = "That thread is in a channel that is not in your list for this team (one you have not joined).".into();
            return;
        }
        self.threads.open = false;
        if self.current.as_deref() != Some(channel.as_str()) {
            self.open_channel(channel);
        }
        self.open_thread(root);
    }

    /// The Threads window: a click on a row opens the thread, Esc closes.
    pub fn threads_ui(&mut self, ui: &mut egui::Ui) {
        if !self.threads.open {
            return;
        }
        let (mut open, mut unfollow, mut more, mut refresh_now, mut read_all) = (None::<(String, String)>, None::<String>, false, false, false);
        let t = &self.threads;
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("threads-list"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border_strong)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ui.ctx(), |ui| {
                ui.set_width(620.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if t.badge() > 0 { format!("Threads ({} unread)", t.badge()) } else { "Threads".to_string() }).strong().size(15.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !t.disabled && ui.add_enabled(!t.busy, egui::Button::new("Refresh")).clicked() {
                            refresh_now = true;
                        }
                        if !t.disabled && ui.add_enabled(t.badge() > 0 && !t.read_all, egui::Button::new("Mark all read")).clicked() {
                            read_all = true;
                        }
                    });
                });
                ui.separator();
                if t.disabled {
                    ui.label(RichText::new("Your server does not use collapsed reply threads.").color(pal().faint));
                } else if let (Some(e), true) = (&t.error, t.rows.is_empty()) {
                    ui.label(RichText::new(format!("Could not load the threads: {e}")).color(pal().error_soft));
                } else if !t.loaded {
                    ui.label(RichText::new("Loading…").color(pal().faint));
                } else if t.rows.is_empty() {
                    ui.label(RichText::new("You follow no threads. Open a thread and click Follow, or reply in one.").color(pal().faint));
                } else {
                    egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                        for r in &t.rows {
                            let who = self.names.get(&r.author).map_or_else(|| "…".to_string(), |n| clean_name(n));
                            let chan = self.channels.iter().find(|c| c.id == r.channel).map_or_else(|| "another channel".to_string(), |c| clean_name(&self.label(c)));
                            let time = when(r.last_reply_at).map(|d| crate::settings::format_date_time(&d, self.settings.is_12h(&self.lang), false)).unwrap_or_default();
                            let replies = if r.replies == 1 { "1 reply".to_string() } else { format!("{} replies", r.replies) };
                            let mark = if r.unread > 0 { "● " } else { "" };
                            let scope = ui.scope(|ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(RichText::new(format!("{mark}{who}  ·  {chan}  ·  {replies}  ·  {time}")).size(11.5).color(if r.unread > 0 { pal().accent } else { pal().faint }));
                                ui.label(RichText::new(&r.text).size(13.5).color(pal().text));
                            });
                            let rect = scope.response.rect;
                            let hit = ui.interact(rect, ui.make_persistent_id(("thread-hit", &r.id)), Sense::click());
                            hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}{who}, {chan}, {replies}, {time}: {}", if r.unread > 0 { "unread, " } else { "" }, clean_to(&r.text, 160))));
                            if hit.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                open = Some((r.id.clone(), r.channel.clone()));
                            }
                            // drawn after the hit area, so it is on top of it
                            let btn = egui::Button::new(RichText::new("Unfollow").size(11.5).color(pal().faint)).frame(false);
                            if widgets::put_at(ui, egui::Rect::from_min_size(egui::pos2(rect.right() - 70.0, rect.top()), vec2(70.0, 16.0)), btn).on_hover_text("Stop following this thread").clicked() {
                                unfollow = Some(r.id.clone());
                            }
                            ui.separator();
                        }
                        if t.more && ui.add_enabled(!t.busy, egui::Button::new("Load more")).clicked() {
                            more = true;
                        }
                    });
                    if let Some(e) = &t.error {
                        ui.label(RichText::new(format!("Could not refresh: {e}")).size(12.0).color(pal().error_soft));
                    }
                }
                ui.label(RichText::new("Click a thread to open it, Esc to close").size(12.0).color(pal().faint));
            });
        if resp.should_close() {
            self.threads.open = false;
        }
        if refresh_now {
            self.fetch_threads(String::new());
        }
        if more && let Some(last) = self.threads.rows.last().map(|r| r.id.clone()) {
            self.fetch_threads(last);
        }
        if read_all {
            self.read_all_threads();
        }
        if let Some(id) = unfollow {
            self.toggle_follow(id);
        }
        if let Some((root, channel)) = open {
            self.open_followed(root, channel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, at: i64) -> Row {
        Row { id: id.into(), channel: "c".into(), author: "u".into(), text: "t".into(), replies: 1, last_reply_at: at, unread: 0, mentions: 0 }
    }

    #[test]
    fn a_page_is_read_leniently() {
        let v = json!({"total": 3, "total_unread_threads": 2, "total_unread_mentions": 1, "threads": [
            {"id": "t1", "reply_count": 4, "last_reply_at": 900, "unread_replies": 2, "unread_mentions": 1,
             "post": {"id": "t1", "channel_id": "c1", "user_id": "u1", "message": "  hello\n\n**world**\u{202E} "}},
            {"id": "t2", "post": {"id": "t2", "channel_id": "c1", "message": ""}},
            {"id": "../x", "post": {"channel_id": "c1"}},
            {"id": "t3", "post": {"id": "t3", "channel_id": "bad id"}},
            {"id": "t4", "reply_count": "many", "last_reply_at": -5, "post": {"id": "t4", "channel_id": "c2", "user_id": 7, "message": "gone", "delete_at": 12}},
            {"post": {"id": "t5", "channel_id": "c2", "message": "id only in the post"}},
            "junk", null
        ]});
        let p = parse(&v);
        assert_eq!((p.total_unread, p.listed), (2, 8));
        let ids: Vec<_> = p.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2", "t5"]);
        assert_eq!((p.rows[0].text.as_str(), p.rows[0].replies, p.rows[0].unread, p.rows[0].mentions, p.rows[0].author.as_str()), ("hello **world**", 4, 2, 1, "u1"));
        assert_eq!((p.rows[1].text.as_str(), p.rows[1].replies, p.rows[1].author.as_str()), ("(no text)", 0, ""));
        for odd in [json!({}), json!({"threads": null}), json!({"threads": "x"}), json!([]), json!(null)] {
            assert_eq!(parse(&odd), Page::default());
        }
    }

    #[test]
    fn long_text_is_one_capped_line() {
        let v = json!({"threads": [{"id": "t", "post": {"id": "t", "channel_id": "c", "message": "word ".repeat(500)}}]});
        let t = &parse(&v).rows[0].text;
        assert!(t.chars().count() <= 161 && t.ends_with('…') && !t.contains('\n'));
    }

    #[test]
    fn pages_merge_newest_first_without_duplicates_and_within_the_cap() {
        let mut rows = vec![row("a", 50), row("b", 40)];
        merge_more(&mut rows, vec![row("b", 45), row("c", 10)]);
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.last_reply_at)).collect::<Vec<_>>(), [("a", 50), ("b", 45), ("c", 10)]);
        let mut many: Vec<Row> = vec![];
        merge_more(&mut many, (0..ROWS_MAX as i64 + 30).map(|i| row(&format!("r{i}"), i)).collect());
        assert_eq!(many.len(), ROWS_MAX);
        assert_eq!(many[0].last_reply_at, ROWS_MAX as i64 + 29); // the oldest are dropped
    }

    #[test]
    fn a_refresh_keeps_older_loaded_rows_only_below_a_full_page() {
        let old = vec![row("a", 50), row("b", 40), row("c", 30), row("d", 20)];
        // page not full: it is the whole list (c and d were unfollowed)
        assert_eq!(refresh(old.clone(), vec![row("a", 60), row("b", 40)], false).len(), 2);
        // page full: rows older than its oldest stay
        let got = refresh(old.clone(), vec![row("a", 60), row("b", 40)], true);
        assert_eq!(got.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        // a thread that moved up into the page is not listed twice
        let moved = refresh(vec![row("a", 30)], vec![row("a", 70), row("b", 40)], true);
        assert_eq!(moved.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // an empty page keeps nothing
        assert!(refresh(old, vec![], true).is_empty());
    }

    #[test]
    fn an_absent_feature_is_told_from_a_real_failure() {
        for e in ["400 Bad Request: collapsed threads are disabled", "404 Not Found: x", "501 Not Implemented: x", "403 Forbidden: x"] {
            assert!(unsupported(e), "{e}");
        }
        for e in ["500 Internal Server Error: x", "401 Unauthorized: x", "timeout", "", "502 Bad Gateway"] {
            assert!(!unsupported(e), "{e}");
        }
    }

    #[test]
    fn following_is_read_from_a_thread_answer() {
        assert!(parse_following(&json!({"id": "t", "is_following": true})));
        assert!(!parse_following(&json!({"id": "t", "is_following": false})));
        assert!(parse_following(&json!({"id": "t"})));
        assert!(parse_following(&json!({"is_following": "no"})));
    }

    #[test]
    fn reading_a_row_lowers_the_count_once() {
        let mut t = ThreadsState { total_unread: 2, rows: vec![Row { unread: 3, mentions: 1, ..row("a", 1) }, row("b", 0)], ..Default::default() };
        assert!(t.mark_row_read("a"));
        assert!(!t.mark_row_read("a") && !t.mark_row_read("b") && !t.mark_row_read("zzz"));
        assert_eq!((t.total_unread, t.rows[0].unread, t.rows[0].mentions), (1, 0, 0));
        t.follow.insert("a".into(), true);
        assert_eq!(t.follow_label("a"), Some(true));
        t.disabled = true;
        assert_eq!((t.badge(), t.follow_label("a")), (0, None));
    }
}
