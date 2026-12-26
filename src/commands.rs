// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Slash commands (spec 033): the server's command list for completion, deciding whether a message is a command, running it with
//! `POST /commands/execute`, and showing its answer. The pure rules are at the top, with tests; the handlers are an `impl App` block (this
//! module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use post_view::{PostView, markdown_body};
use serde_json::Value;

/// Most commands kept from the server's list, and the longest trigger accepted.
const MAX_COMMANDS: usize = 200;
const MAX_TRIGGER: usize = 64;
/// Most lines and longest line of an answer shown to the user.
const NOTICE_LINES: usize = 40;
/// Long enough for an address in the middle of a line; the whole text is bounded too.
const NOTICE_LINE: usize = 4000;
const NOTICE_TOTAL: usize = 16_000;

/// Commands every Mattermost server has, used for running (and completing) a command before the server's list has arrived or when it
/// could not be read. A trigger the server does not know is refused by the server with its reason and the text comes back.
const BUILTIN: [&str; 22] = ["away", "code", "collapse", "dnd", "echo", "expand", "groupmsg", "header", "invite", "join", "kick", "leave", "me", "msg", "mute", "offline", "online", "open", "purpose", "remove", "rename", "shrug"];

/// Commands that change my presence: after one, ask for it again.
const STATUS_TRIGGERS: [&str; 4] = ["away", "dnd", "offline", "online"];
/// Commands that change which channels I am in or how they are named: after one, load the channel list again.
const CHANNEL_TRIGGERS: [&str; 12] = ["groupmsg", "header", "invite", "join", "kick", "leave", "msg", "mute", "open", "purpose", "remove", "rename"];

/// One command as offered for completion; every text is cleaned and capped.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub trigger: String,
    pub hint: String,
    pub desc: String,
}

/// A trigger is lowercase letters, digits, `-` and `_` (the server compares case-insensitively, so it is lowercased first).
fn valid_trigger(t: &str) -> bool {
    !t.is_empty() && t.len() <= MAX_TRIGGER && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// The server's list (`GET /teams/{id}/commands/autocomplete`), cleaned: odd triggers are dropped, texts capped, no repeats, sorted,
/// at most `MAX_COMMANDS`. Anything that is not a list gives an empty one.
pub fn parse_list(v: &Value) -> Vec<Command> {
    let mut list: Vec<Command> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let trigger = c["trigger"].as_str()?.trim_start_matches('/').to_lowercase();
            valid_trigger(&trigger).then(|| Command { trigger, hint: clean_to(c["auto_complete_hint"].as_str().unwrap_or(""), 80), desc: clean_to(c["auto_complete_desc"].as_str().unwrap_or(""), 160) })
        })
        .collect();
    list.sort_by(|a, b| a.trigger.cmp(&b.trigger));
    list.dedup_by(|a, b| a.trigger == b.trigger);
    list.truncate(MAX_COMMANDS);
    list
}

/// The command a message starts with: `/word` as the very first thing, but not `//` (an escaped slash: the message is sent as text) and
/// not a path (`/usr/bin`: the first word must look like a trigger). Lowercased.
pub fn trigger_of(msg: &str) -> Option<String> {
    let rest = msg.strip_prefix('/')?;
    let word = rest.split(char::is_whitespace).next()?.to_lowercase();
    valid_trigger(&word).then_some(word)
}

/// What came back from running a command.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Text for me alone (an ephemeral answer), cleaned.
    pub notice: Option<String>,
    /// Where the server wants me to go, as it said it (checked by `goto`).
    pub goto: Option<String>,
    pub trigger: String,
}

/// The answer text as plain, cleaned lines: control characters and invisible marks are gone, lines and their number are capped.
pub fn notice_text(text: &str) -> Option<String> {
    let bounded = text.char_indices().nth(NOTICE_TOTAL).map_or(text, |(i, _)| &text[..i]);
    let all: Vec<&str> = bounded.lines().collect();
    let mut lines: Vec<String> = all.iter().take(NOTICE_LINES).map(|l| clean_to(l, NOTICE_LINE)).collect();
    if all.len() > NOTICE_LINES {
        lines.push("…".into());
    }
    let t = lines.join("\n");
    (!t.trim().is_empty()).then(|| t.trim().to_string())
}

/// `notice_text` of a command answer or a private post: Slack links become Markdown first, so both copies of an answer read the same.
fn answer_text(text: &str) -> Option<String> {
    let bounded = text.char_indices().nth(NOTICE_TOTAL).map_or(text, |(i, _)| &text[..i]);
    notice_text(&cards::slack_links(bounded))
}

/// Read the server's answer. An `in_channel` answer is posted by the server itself (it arrives like any message), so only the other kinds
/// (ephemeral, or none given) are shown. `trigger_id` tells which dialog event is this command's (`interact.rs`).
pub fn outcome(v: &Value) -> Outcome {
    let shown = v["response_type"].as_str() != Some("in_channel");
    let trigger = v["trigger_id"].as_str().filter(|t| t.len() <= 512).unwrap_or("").to_string();
    Outcome { trigger, notice: if shown { v["text"].as_str().and_then(answer_text) } else { None }, goto: v["goto_location"].as_str().filter(|g| !g.is_empty() && g.len() <= 2048).map(String::from) }
}

/// What to do with a `goto_location`.
#[derive(Debug, PartialEq)]
pub enum Goto {
    /// A page of this server that the app shows itself.
    Here(permalink::Link),
    /// A web page (https), to open in the browser.
    Web(String),
    /// Nothing we may open.
    No,
}

/// A relative address (`/team/channels/name`) belongs to this server; anything else must be a safe https link. Never anything else: no
/// `//host` (which a browser reads as another site), no `javascript:`, no login in the address.
pub fn goto(server: &str, loc: &str) -> Goto {
    let abs = if let Some(rel) = loc.strip_prefix('/') {
        if rel.starts_with('/') || rel.starts_with('\\') {
            return Goto::No;
        }
        format!("{}/{rel}", server.trim_end_matches('/'))
    } else {
        loc.to_string()
    };
    if let Some(l) = permalink::parse(server, &abs) {
        return Goto::Here(l);
    }
    match url::Url::parse(&abs) {
        Ok(u) if u.scheme() == "https" && markdown::safe_url(&abs) => Goto::Web(u.to_string()),
        _ => Goto::No,
    }
}

/// Most notes kept; the oldest goes first.
const MAX_NOTES: usize = 5;

/// A message only I can see.
#[derive(Debug, Default)]
pub struct Note {
    channel: String,
    /// The thread it belongs to ("": the channel itself).
    root: String,
    /// The server's post id ("" while only the command's HTTP answer has arrived).
    pub id: String,
    text: String,
    cards: Vec<cards::Card>,
    /// It answers a command I ran. The server sends such an answer twice (the HTTP answer and a live event): the two are one note.
    answer: bool,
    /// It came after the last command was sent, so it may be that command's other copy.
    fresh: bool,
}

impl Note {
    /// Shown at the reply box of the open thread, not at the channel's (where it is while its thread is closed).
    pub fn in_thread(&self, open: Option<&str>) -> bool {
        !self.root.is_empty() && open == Some(self.root.as_str())
    }
}

/// A click on a card in a note, and the note to dismiss.
pub type NoteDid = (Option<crate::interact::Click>, Option<usize>);

/// How long a command's page waits for the reloaded channel list.
const GOTO_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// What the app keeps about commands. Reset on sign-out and team switch.
#[derive(Default)]
pub struct State {
    /// The team the list is for (an answer for another team is dropped).
    team: String,
    list: Vec<Command>,
    /// What only I can see, shown above the message box of its channel, or of its thread while that is open: command answers and the server's ephemeral posts, oldest first.
    pub notes: Vec<Note>,
    /// A page to open once the channel list has been reloaded (a `/join` answer points at a channel I only just joined).
    goto_after: Option<(permalink::Link, std::time::Instant)>,
    /// A web page to open in the browser this frame.
    pub open: Option<String>,
}

impl State {
    fn push(&mut self, note: Note) {
        self.notes.push(Note { fresh: true, ..note });
        if self.notes.len() > MAX_NOTES {
            self.notes.remove(0);
        }
    }

    /// A command's HTTP answer.
    fn answered(&mut self, (channel, root): (String, String), text: String) {
        match self.notes.iter_mut().find(|n| n.fresh && !n.answer && (&n.channel, &n.root) == (&channel, &root) && n.text == text) {
            Some(n) => n.answer = true,
            None => self.push(Note { channel, root, text, answer: true, ..Default::default() }),
        }
    }

    /// A command is being sent: the last answer at this message box goes, and no older note can stand in for the new one.
    fn asked(&mut self, channel: &str, root: &str) {
        self.notes.retain(|n| !n.answer || (n.channel.as_str(), n.root.as_str()) != (channel, root));
        self.notes.iter_mut().for_each(|n| n.fresh = false);
    }

    /// A live ephemeral post.
    fn ephemeral(&mut self, p: &api::Post) {
        let text = answer_text(&p.message).unwrap_or_default();
        let cards = p.props.cards.clone();
        if text.is_empty() && cards.is_empty() {
            self.notes.retain(|n| n.id != p.id); // edited to nothing
            return;
        }
        let twin = |n: &Note| n.id == p.id || (n.id.is_empty() && n.answer && (&n.channel, &n.root) == (&p.channel_id, &p.root_id) && n.text == text);
        match self.notes.iter_mut().find(|n| twin(n)) {
            Some(n) => (n.id, n.text, n.cards) = (p.id.clone(), text, cards),
            None => self.push(Note { channel: p.channel_id.clone(), root: p.root_id.clone(), id: p.id.clone(), text, cards, ..Default::default() }),
        }
    }

    /// The server changed an ephemeral post (a `post_edited` for its id).
    pub fn edited(&mut self, p: &api::Post) {
        if !p.id.is_empty() && self.notes.iter().any(|n| n.id == p.id) {
            self.ephemeral(p);
        }
    }

    /// The notes that belong `here`, newest first, in a box above a message box.
    pub fn draw(&self, ui: &mut egui::Ui, view: &crate::post_view::PostView, here: impl Fn(&Note) -> bool) -> NoteDid {
        let (mut click, mut close) = (None, None);
        if !self.notes.iter().any(&here) {
            return (click, close);
        }
        let fade = crate::motion::appear(ui.ctx(), ui.scope_id().with("cmd_notice"), crate::motion::BASE);
        let prev = ui.opacity();
        ui.set_opacity(prev * fade);
        egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(8).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("notes").max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, n) in self.notes.iter().enumerate().rev().filter(|(_, n)| here(n)) {
                    ui.push_id(("note", i), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Only visible to you").size(11.0).color(pal().faint));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                let x = ui.small_button("✕").on_hover_text("Dismiss");
                                crate::a11y::name(&x, "Dismiss");
                                if x.clicked() {
                                    close = Some(i);
                                }
                            });
                        });
                        if !n.text.is_empty() {
                            markdown_body(ui, &format!("note:{i}"), &n.text, &[], view);
                        }
                        click = click.take().or(cards::draw(ui, &n.cards, view, &n.id, &n.channel));
                    });
                }
                crate::a11y::reveal(ui);
            });
        });
        ui.set_opacity(prev);
        ui.add_space(6.0);
        (click, close)
    }

    /// Is this message a command to run? Any first word shaped like a trigger is: the server's list leaves out commands without
    /// autocomplete and may not have arrived, and a command must never be posted to the channel as text. An unknown one is refused by
    /// the server and the text comes back (start with `//` or a space to post it).
    pub fn is_command(&self, msg: &str) -> bool {
        trigger_of(msg).is_some()
    }

    /// Suggestions for `/prefix`: the server's list, or the built-ins until it has come.
    pub fn suggest(&self, prefix: &str) -> Vec<(String, String)> {
        let list: Vec<(String, String, String)> = if self.list.is_empty() { BUILTIN.iter().map(|b| (b.to_string(), String::new(), String::new())).collect() } else { self.list.iter().map(|c| (c.trigger.clone(), c.hint.clone(), c.desc.clone())).collect() };
        complete::suggest_commands(prefix, &list, complete::MAX_ROWS)
    }
}

impl App {
    /// The list of commands for a team came in.
    pub fn on_command_list(&mut self, team: String, list: Vec<Command>) {
        if self.team_id() == Some(team.as_str()) {
            self.cmdst.team = team;
            self.cmdst.list = list;
        }
    }

    /// Ask for the commands of the current team (a best-effort request: without it the built-ins still work).
    pub fn load_commands(&mut self) {
        self.cmdst = State::default();
        if let Some(t) = self.team_id().map(String::from) {
            self.cmd(Cmd::CommandList(t));
        }
    }

    /// After a reconnect: ask again for a list that never came (the notes and the rest of the state stay).
    pub fn retry_commands(&mut self) {
        if self.cmdst.list.is_empty() && let Some(t) = self.team_id().map(String::from) {
            self.cmd(Cmd::CommandList(t));
        }
    }

    /// Suggestions for `~prefix` from the channels of this team I am in (public and private).
    pub fn channel_items(&self, prefix: &str) -> Vec<(String, String)> {
        complete::suggest_channels(prefix, &local_channels(&self.channels), complete::MAX_ROWS)
    }

    /// Run `msg` as a command if it is one (returns true: it is on its way and the caller must not send it as a post).
    pub fn try_command(&mut self, channel: &str, root: &str, msg: &str) -> bool {
        let Some(trigger) = trigger_of(msg).filter(|_| self.cmdst.is_command(msg)) else { return false };
        let Some(team) = self.team_id().map(String::from) else { return false };
        self.status = format!("Running /{trigger}…");
        self.cmdst.asked(channel, root);
        self.cmdst.goto_after = None;
        self.cmd(Cmd::Command { team, channel: channel.to_string(), root: root.to_string(), command: msg.trim_end().to_string() });
        true
    }

    /// A command ran. Show what it says, go where it says, and refresh what it may have changed.
    pub fn on_command_done(&mut self, team: String, place: (String, String), trigger: String, out: Outcome) {
        if !self.logged_in {
            return; // an answer from a session that has ended
        }
        if self.status.starts_with("Running /") {
            self.status.clear();
        }
        let here = self.team_id() == Some(team.as_str());
        self.interact.asked(out.trigger, place.0.clone(), team.clone());
        if let Some(n) = out.notice {
            self.cmdst.answered(place, n);
        }
        if !here {
            return;
        }
        if STATUS_TRIGGERS.contains(&trigger.as_str()) {
            self.who.my_status_set = None;
            self.who.presence_asked = -1000.0; // the dot shows what the server says now
        }
        if CHANNEL_TRIGGERS.contains(&trigger.as_str()) {
            self.cmd(Cmd::Channels(team));
        }
        if let Some(g) = out.goto {
            self.follow_goto(&g, CHANNEL_TRIGGERS.contains(&trigger.as_str()));
        }
    }

    /// Open the page a command or card button asked for. `listing`: the channel list is already being reloaded.
    pub fn follow_goto(&mut self, loc: &str, listing: bool) {
        match goto(&self.server, loc) {
            Goto::Here(l) => {
                if matches!(&l, permalink::Link::Channel { team, name } if self.teams.get(self.team).is_some_and(|t| &t.name == team) && !self.channels.iter().any(|c| &c.name == name)) {
                    self.cmdst.goto_after = Some((l, std::time::Instant::now())); // not in the list yet: open it when the reloaded list is here
                    if !listing && let Some(t) = self.team_id().map(String::from) {
                        self.cmd(Cmd::Channels(t));
                    }
                } else {
                    self.open_link(l);
                }
            }
            Goto::Web(u) => self.cmdst.open = Some(u),
            Goto::No => self.status = "An integration asked to open an address that is not allowed. It was not opened.".into(),
        }
    }

    /// The channel list was reloaded: open the page a command asked for, if it is there now.
    pub fn after_channels(&mut self) {
        // an older answer (asked before the join) may come first: keep waiting until the channel is in the list
        self.cmdst.goto_after.take_if(|g| g.1.elapsed() >= GOTO_WAIT); // long after the command it would pull me away
        if matches!(&self.cmdst.goto_after, Some((permalink::Link::Channel { team, name }, _)) if self.teams.get(self.team).is_some_and(|t| &t.name == team) && self.channels.iter().any(|c| &c.name == name))
            && let Some((l, _)) = self.cmdst.goto_after.take()
        {
            self.open_link(l);
        }
    }

    /// The server showed me a post that nobody else sees.
    pub fn on_ephemeral(&mut self, p: api::Post) {
        if self.logged_in {
            self.cmdst.ephemeral(&p);
        }
    }

    /// The notes of this channel, above the message box, until dismissed or the team changes.
    pub fn notice_ui(&mut self, ui: &mut egui::Ui) {
        let open = self.thread.as_ref().map(|t| t.root.as_str());
        let view = crate::view_of!(self, false, false, None);
        let did = self.cmdst.draw(ui, &view, |n| self.current.as_ref() == Some(&n.channel) && !n.in_thread(open));
        self.note_did(did);
    }

    /// What was clicked in the notes: a card's button, "Dismiss".
    pub fn note_did(&mut self, (click, close): NoteDid) {
        if let Some(c) = click {
            self.card_click(c);
        }
        if let Some(i) = close {
            self.cmdst.notes.remove(i);
        }
    }
}

/// (URL name, display name) of the channels of my own list that `~` may offer: public and private ones that are not archived. Nothing
/// outside my list is ever added here; the server's answer (which it limits to what I may see) is merged in by the caller.
fn local_channels(channels: &[api::Channel]) -> Vec<(String, String)> {
    channels.iter().filter(|c| matches!(c.kind.as_str(), "O" | "P") && c.delete_at == 0 && api::safe_id(&c.name).is_ok()).map(|c| (c.name.clone(), clean_name(&c.display_name))).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_local_channel_candidates_come_only_from_my_list_and_skip_archived_and_messages() {
        let ch = |name: &str, kind: &str, del: i64| -> api::Channel { serde_json::from_value(serde_json::json!({"id": name, "display_name": name, "name": name, "type": kind, "delete_at": del})).unwrap() };
        let mine = vec![ch("open", "O", 0), ch("secret", "P", 0), ch("old", "O", 3), ch("dm", "D", 0), ch("group", "G", 0)];
        let names: Vec<String> = super::local_channels(&mine).into_iter().map(|c| c.0).collect();
        assert_eq!(names, ["open", "secret"]);
        assert!(super::local_channels(&[]).is_empty(), "a private channel that is not in my list is never produced");
    }

    use super::*;
    use serde_json::json;

    fn eph(id: &str, channel: &str, message: &str) -> api::Post {
        serde_json::from_value(json!({"id": id, "user_id": "u", "channel_id": channel, "message": message, "type": "system_ephemeral"})).unwrap()
    }

    #[test]
    fn the_demo_window_shows_an_ephemeral_card_and_a_bot_card() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        app.me = Some(demo::me());
        *app.channels = demo::channels();
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://x.test".into());
        app.current = Some("c-engineering".into());
        let post = |id: &str, title: &str| -> api::Post {
            serde_json::from_value(json!({"id": id, "user_id": "u", "channel_id": "c-engineering", "message": "", "create_at": 1, "props": {"attachments": [{"title": title, "title_link": "https://a.com", "text": "body", "color": "good", "fields": [{"title": "f", "value": 1}], "image_url": "https://a.com/i.png", "actions": [{"id": "a1", "name": "Approve"}, {}]}]}})).unwrap()
        };
        let mut seen = String::new();
        for i in 0..4 {
            if i == 1 {
                app.posts = vec![post("p1", "Build failed")]; // after the demo scene has filled its own
                app.list.more = true; // (the channel's introduction would push the card out of view)
                app.on_ephemeral(post("e1", "Connect your account"));
            }
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            seen = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("|");
        }
        for want in ["Build failed", "Connect your account", "Only visible to you", "Approve", "Some buttons or menus are not available"] {
            assert!(seen.contains(want), "{want}: {seen}");
        }
    }

    #[test]
    fn a_note_of_a_thread_shows_at_its_reply_box_while_it_is_open() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "thread");
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            app.demo_tick(&ctx);
            out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { t.galley.text().contains("only for me").then_some(t.pos.x) } else { None }).collect::<Vec<_>>()
        };
        for _ in 0..8 {
            frame(&mut app);
        }
        let (channel, root) = app.thread.as_ref().map(|t| (t.channel.clone(), t.root.clone())).expect("the scene opens a thread");
        app.on_command_done("t".into(), (channel.clone(), root.clone()), "echo".into(), Outcome { notice: Some("only for me".into()), ..Default::default() });
        app.on_ephemeral(api::Post { root_id: root, ..eph("e1", &channel, "only for me") });
        assert_eq!(app.cmdst.notes.len(), 1, "both copies are one note");
        let side = |xs: Vec<f32>| xs.into_iter().map(|x| x > 900.0).collect::<Vec<_>>();
        assert_eq!(side((0..3).map(|_| frame(&mut app)).last().unwrap()), [true]);
        app.thread = None;
        assert_eq!(side((0..3).map(|_| frame(&mut app)).last().unwrap()), [false], "nothing is lost with the panel");
    }

    #[test]
    fn a_command_answer_that_arrives_twice_is_one_note() {
        let raw = format!("{} <mailto:a@b.c|mail> <ftp://x|f> <https://a.com/{}|here>", "w".repeat(500), "p".repeat(900));
        let raw = raw.as_str();
        for http_first in [true, false] {
            let mut s = State::default();
            for step in if http_first { [0, 1] } else { [1, 0] } {
                match step {
                    0 => s.answered(("c".into(), String::new()), outcome(&json!({"text": raw})).notice.unwrap()),
                    _ => s.ephemeral(&eph("p1", "c", &raw.replace("<mailto:a@b.c|mail>", "[mail](mailto:a@b.c)"))),
                }
            }
            assert_eq!(s.notes.len(), 1, "http first: {http_first}");
            assert!(s.notes[0].id == "p1" && s.notes[0].answer);
        }
    }

    #[test]
    fn an_old_private_note_does_not_swallow_a_new_answer_and_an_empty_edit_removes_it() {
        let mut s = State::default();
        s.ephemeral(&eph("old", "c", "done"));
        s.asked("c", "");
        s.answered(("c".into(), String::new()), "done".into());
        assert_eq!(s.notes.len(), 2);
        s.ephemeral(&eph("new", "c", "done"));
        assert_eq!((s.notes.len(), s.notes[1].id.as_str()), (2, "new"));
        s.edited(&eph("old", "c", " "));
        assert_eq!(s.notes.len(), 1);
    }

    #[test]
    fn a_long_line_keeps_its_address_and_stays_bounded() {
        let url = format!("https://a.com/{}", "q".repeat(600));
        assert_eq!(notice_text(&format!("{} {url}", "w".repeat(400))).unwrap().split(' ').nth(1), Some(url.as_str()));
        let huge = notice_text(&format!("{}\n", "x".repeat(3999)).repeat(100)).unwrap();
        assert!(huge.chars().count() <= NOTICE_TOTAL + 8, "{}", huge.len());
    }

    #[test]
    fn ephemeral_posts_are_capped_updated_and_the_empty_ones_dropped() {
        let mut s = State::default();
        s.ephemeral(&eph("e", "c", " \n "));
        assert!(s.notes.is_empty());
        for i in 0..20 {
            s.ephemeral(&eph(&format!("p{i}"), "c", "same words"));
        }
        assert_eq!((s.notes.len(), s.notes.last().unwrap().id.as_str()), (MAX_NOTES, "p19"));
        s.edited(&eph("p19", "c", "new words"));
        s.edited(&eph("other", "c", "not a note"));
        assert_eq!((s.notes.len(), s.notes.last().unwrap().text.as_str()), (MAX_NOTES, "new words"));
    }

    fn state(list: &[&str]) -> State {
        State { list: list.iter().map(|t| Command { trigger: t.to_string(), hint: String::new(), desc: String::new() }).collect(), ..Default::default() }
    }

    #[test]
    fn finds_the_command_a_message_starts_with() {
        assert_eq!(trigger_of("/me waves"), Some("me".into()));
        assert_eq!(trigger_of("/ShRuG"), Some("shrug".into()));
        assert_eq!(trigger_of("/away"), Some("away".into()));
        assert_eq!(trigger_of("/me\nsecond line"), Some("me".into()));
        assert_eq!(trigger_of("/my-cmd_2 x"), Some("my-cmd_2".into()));
        for no in ["", "/", "//me hi", "/usr/bin/env", "/ me", " /me", "hi /me", "/me.", "/http://x", "/\u{202E}me", &format!("/{}", "a".repeat(65))] {
            assert_eq!(trigger_of(no), None, "{no:?}");
        }
    }

    #[test]
    fn only_known_commands_are_run() {
        let s = state(&["poll", "jira"]);
        for yes in ["/me hi", "/shrug", "/poll a b", "/JIRA x", "/join ~town-square", "/hidden-custom x"] {
            assert!(s.is_command(yes), "{yes}"); // also ones the list does not hold: the server decides
        }
        for no in ["/usr/bin", "//me hi", "hello", "/home/me", " /me"] {
            assert!(!s.is_command(no), "{no}");
        }
        assert!(State::default().is_command("/poll")); // before the list is here
    }

    #[test]
    fn the_server_list_is_cleaned_and_bounded() {
        let v = json!([
            {"trigger": "shrug", "auto_complete_hint": "[message]", "auto_complete_desc": "Adds ¯\\_(ツ)_/¯"},
            {"trigger": "Away", "auto_complete_desc": "line\u{0}\u{202E}one\ntwo"},
            {"trigger": "/slashed"},
            {"trigger": "bad trigger"}, {"trigger": "../x"}, {"trigger": ""}, {"trigger": 5}, {"hint": "no trigger"}, 7, null,
            {"trigger": "shrug", "auto_complete_hint": "dup"},
            {"trigger": "long", "auto_complete_hint": "h".repeat(500), "auto_complete_desc": "d".repeat(500)},
        ]);
        let l = parse_list(&v);
        assert_eq!(l.iter().map(|c| c.trigger.as_str()).collect::<Vec<_>>(), ["away", "long", "shrug", "slashed"]);
        assert_eq!(l[0].desc, "lineonetwo"); // control characters and invisible marks are gone
        assert_eq!(l[1].hint.chars().count(), 81);
        assert_eq!(l[1].desc.chars().count(), 161);
        assert!(parse_list(&json!({"trigger": "x"})).is_empty());
        assert!(parse_list(&Value::Null).is_empty());
        let many: Vec<Value> = (0..1000).map(|i| json!({"trigger": format!("c{i}")})).collect();
        assert_eq!(parse_list(&Value::Array(many)).len(), MAX_COMMANDS);
    }

    #[test]
    fn answers_are_shown_unless_the_server_posts_them() {
        let o = outcome(&json!({"response_type": "ephemeral", "text": "You are now away"}));
        assert_eq!(o, Outcome { notice: Some("You are now away".into()), goto: None, trigger: String::new() });
        assert_eq!(outcome(&json!({"text": "no type given"})).notice.as_deref(), Some("no type given"));
        assert_eq!(outcome(&json!({"response_type": "in_channel", "text": "*waves*"})), Outcome::default()); // the server posts it
        assert_eq!(outcome(&json!({"response_type": "ephemeral", "text": "  \n "})).notice, None);
        assert_eq!(outcome(&json!({})), Outcome::default());
        assert_eq!(outcome(&json!({"goto_location": "/team/channels/x"})).goto.as_deref(), Some("/team/channels/x"));
        assert_eq!(outcome(&json!({"goto_location": "x".repeat(3000)})).goto, None);
        assert_eq!(outcome(&json!({"text": 5, "goto_location": 5})), Outcome::default());
        let long: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let n = notice_text(&long).unwrap();
        assert_eq!(n.lines().count(), NOTICE_LINES + 1);
        assert!(n.ends_with('…'));
        assert!(notice_text(&"x".repeat(10_000)).unwrap().chars().count() <= NOTICE_LINE + 1);
        assert_eq!(notice_text("a\u{7}b\r\nc").as_deref(), Some("ab\nc"));
    }

    #[test]
    fn goto_only_opens_this_server_or_https() {
        const S: &str = "https://chat.example.com";
        assert_eq!(goto(S, "/team/channels/town-square"), Goto::Here(permalink::Link::Channel { team: "team".into(), name: "town-square".into() }));
        assert_eq!(goto(S, "https://chat.example.com/team/channels/off-topic"), Goto::Here(permalink::Link::Channel { team: "team".into(), name: "off-topic".into() }));
        assert_eq!(goto(S, "/team/pl/abcdefghijklmnopqrstuvwxyz"), Goto::Here(permalink::Link::Post("abcdefghijklmnopqrstuvwxyz".into())));
        assert_eq!(goto("https://chat.example.com/", "/team/channels/a"), Goto::Here(permalink::Link::Channel { team: "team".into(), name: "a".into() }));
        assert_eq!(goto(S, "https://docs.example.org/page?x=1"), Goto::Web("https://docs.example.org/page?x=1".into()));
        assert_eq!(goto(S, "/some/other/page"), Goto::Web("https://chat.example.com/some/other/page".into())); // same server, not a page the app knows
        for bad in ["//evil.example/x", "/\\evil.example", "http://docs.example.org/", "javascript:alert(1)", "file:///etc/passwd", "https://user:pw@evil.example/", "mailto:a@b.c", "evil.example", "myapp://x", ""] {
            assert_eq!(goto(S, bad), Goto::No, "{bad:?}");
        }
        assert_eq!(goto("http://localhost:8065", "/team/channels/a"), Goto::Here(permalink::Link::Channel { team: "team".into(), name: "a".into() })); // a local test server
        assert_eq!(goto("http://localhost:8065", "/other"), Goto::No); // not https, not a known page
    }

    #[test]
    fn completion_falls_back_to_the_built_ins() {
        assert!(State::default().suggest("shr").iter().any(|s| s.0 == "/shrug "));
        let mut s = state(&["poll"]);
        s.list[0].hint = "[question]".into();
        assert_eq!(s.suggest("")[0], ("/poll ".to_string(), "/poll [question]".to_string()));
        assert!(s.suggest("shr").is_empty()); // the server's list wins once it is here
    }
}
