// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! "Confirm before @all / @channel / @here in a big channel" (server setting `EnableConfirmNotificationsToChannel`, as the web app).
//! The text stays in its box while asking; a confirmation only lets the box's own send path (and all its checks) run once more.
//! shortcut: the `use_channel_mentions` permission is not read, so someone without it is asked too; if that
//! bothers anyone, ask `admin::perms::Access` (it reads system roles only so far: channel and team roles are needed too).

use super::*;

/// The web app asks when a channel has more members than this.
const NOTIFY_ALL_MEMBERS: i64 = 5;
/// shortcut: a count this old is still believed, so a channel that just grew past five is not asked about; drop the count on
/// `user_added` (followed for the channel list only, see `WsEvent::ChannelMember`) if that matters.
const COUNT_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const COUNTS_MAX: usize = 200;

/// A slash command whose text is not posted as a message (`/me` and `/shrug` are, so they are asked about like any other).
pub fn quiet_command(cmds: &commands::State, msg: &str) -> bool {
    cmds.is_command(msg) && !matches!(commands::trigger_of(msg).as_deref(), Some("me" | "shrug"))
}

/// A message held back until it is confirmed.
pub struct Mass {
    channel: String,
    /// Thread root for a reply, "" for the channel box.
    root: String,
    msg: String,
    word: &'static str,
    /// Members of the channel (0: the server did not say); `None` until asked and answered.
    members: Option<i64>,
    asked: bool,
    ok: bool,
}

impl Mass {
    /// Is the question on screen (so the window is modal)?
    pub fn open(&self) -> bool {
        !self.ok
    }
}

/// The first channel-wide mention in `text`, outside code (the web app's `(?:\B|\b_+)@(channel|all|here)(?!(\.|-|_)*[^\W_])`).
pub fn find(text: &str) -> Option<&'static str> {
    if !text.contains('@') {
        return None;
    }
    let code = markdown::code_ranges(text);
    text.match_indices('@').find_map(|(i, _)| {
        if code.iter().any(|r| r.contains(&i)) || text[..i].trim_end_matches('_').ends_with(|c: char| c.is_ascii_alphanumeric()) {
            return None;
        }
        let rest = &text[i + 1..];
        ["channel", "all", "here"].into_iter().find(|w| {
            rest.get(..w.len()).is_some_and(|s| s.eq_ignore_ascii_case(w)) && !rest[w.len()..].trim_start_matches(['.', '-', '_']).starts_with(|c: char| c.is_ascii_alphanumeric())
        })
    })
}

/// The confirmed text for this box, once (`None`: nothing was confirmed for it).
pub fn take_confirmed(slot: &mut Option<Mass>, channel: &str, root: &str) -> Option<String> {
    slot.take_if(|m| m.ok && m.channel == channel && m.root == root).map(|m| m.msg)
}

/// Must `msg` wait for a confirmation? If so it is remembered in `slot` (the caller keeps the text in its box).
pub fn hold(slot: &mut Option<Mass>, on: bool, confirmed: Option<&str>, channel: &str, root: &str, msg: &str) -> bool {
    if !on || confirmed == Some(msg) {
        return false;
    }
    let Some(word) = find(msg) else { return false };
    *slot = Some(Mass { channel: channel.into(), root: root.into(), msg: msg.into(), word, members: None, asked: false, ok: false });
    true
}

/// The question before a message to everybody.
#[derive(Default)]
pub struct State {
    /// A message with @all, @channel or @here waiting to be confirmed.
    pub open: Option<massmention::Mass>,
    /// The box (0 channel, 1 reply) that gets the focus back once that dialog is gone.
    pub focus: Option<usize>,
    /// Channel sizes lately seen (and when), so a small channel is not even asked about.
    pub counts: HashMap<String, (i64, std::time::Instant)>,
}

impl App {
    /// A channel's member count arrived: a small channel needs no question.
    pub(crate) fn mass_members(&mut self, channel: &str, members: i64) {
        if members > 0 {
            if self.mass.counts.len() >= COUNTS_MAX {
                self.mass.counts.clear();
            }
            self.mass.counts.insert(channel.to_string(), (members, std::time::Instant::now()));
        }
        if let Some(m) = self.mass.open.as_mut().filter(|m| m.channel == channel && m.members.is_none()) {
            m.members = Some(members);
            m.ok |= (1..=NOTIFY_ALL_MEMBERS).contains(&members);
            self.ctx.request_repaint();
        }
    }

    pub(crate) fn known_small(&self, channel: &str) -> bool {
        self.mass.counts.get(channel).is_some_and(|(n, at)| *n <= NOTIFY_ALL_MEMBERS && at.elapsed() < COUNT_TTL)
    }

    pub(crate) fn mass_ui(&mut self, ui: &mut egui::Ui) {
        // the frame after the dialog went: its modal layer no longer takes the focus away from the box
        if let Some(id) = self.mass.focus.take().and_then(|b| self.boxes.ids[b]) {
            ui.memory_mut(|mem| mem.request_focus(id));
        }
        let Some(mut m) = self.mass.open.take() else { return };
        // the box it came from is gone (another channel, the thread closed): forget it, the text is kept as a draft
        let forward = m.root == crate::forward::MASS_ROOT;
        let there = if forward {
            matches!(&self.post_dlg, Some(crate::forward::PostDlg::Forward { dest: Some(d), .. }) if *d == m.channel)
        } else if m.root.is_empty() { self.current.as_ref() == Some(&m.channel) } else { self.thread.as_ref().is_some_and(|t| t.root == m.root) };
        if !there {
            return;
        }
        if m.ok {
            self.mass.open = Some(m); // the box sends it on the next frame
            return;
        }
        if !std::mem::replace(&mut m.asked, true) {
            self.cmd(Cmd::MemberCount(m.channel.clone()));
            // or a second Enter, a moment later, still types into the box
            let held = if forward { ui.memory(|mem| mem.focused()) } else { self.boxes.ids[usize::from(!m.root.is_empty())] };
            if let Some(id) = held {
                ui.memory_mut(|mem| mem.surrender_focus(id));
            }
        }
        let title = format!("Notify everyone with @{}?", m.word);
        let answer = kit::confirm(ui, dialog::Dialog::new("confirm_mass", &title).keep_on_backdrop().no_default(), "Send", false, |ui| {
            let who = match m.members {
                None => "Checking how many people are in this channel…".to_string(),
                Some(n) if n > 1 => format!("This message can notify up to {} people in this channel.", n - 1),
                Some(_) => "This message can notify everyone in this channel.".to_string(),
            };
            ui.label(kit::muted(&who));
            true
        });
        let (go, cancel) = (answer == Some(true), answer == Some(false));
        if cancel && !forward {
            self.mass.focus = Some(usize::from(!m.root.is_empty()));
        } else if !cancel {
            m.ok = go;
            self.mass.open = Some(m);
        }
        if go || cancel {
            ui.ctx().request_repaint(); // one more frame: the box sends it, or takes the focus back
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_wide_mentions_are_found_as_the_web_app_finds_them() {
        for (text, want) in [("@all", "all"), ("hi @Channel.", "channel"), ("(@here)", "here"), ("_@all_", "all"), ("é@all", "all"), ("`x` @all-", "all"), ("> @here", "here"), ("@alll @all", "all")] {
            assert_eq!(find(text), Some(want), "{text}");
        }
        for text in ["", "all", "a@all", "a_@all", "@alls", "@all.x", "@all_2", "@hereby", "@é", "`@all`", "```\n@channel\n```", "x\n\n    @here"] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn a_confirmation_counts_once_and_only_for_its_box_and_text() {
        let mut slot = None;
        assert!(!hold(&mut slot, false, None, "c", "", "@all"));
        assert!(!hold(&mut slot, true, None, "c", "", "hello") && slot.is_none());
        assert!(hold(&mut slot, true, None, "c", "", "@all"));
        assert_eq!(take_confirmed(&mut slot, "c", ""), None, "not confirmed yet");
        slot.as_mut().unwrap().ok = true;
        assert_eq!(take_confirmed(&mut slot, "c", "root"), None);
        let ok = take_confirmed(&mut slot, "c", "");
        assert!(slot.is_none() && !hold(&mut slot, true, ok.as_deref(), "c", "", "@all"));
        assert!(hold(&mut slot, true, ok.as_deref(), "c", "", "@all changed"), "another text asks again");
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;
    use crate::demo::frame;

    /// A demo window with a thread open in the open channel, and a way to run frames with some input.
    fn app() -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frame(&mut app, vec![]);
        app.caps.confirm_mentions = true;
        (ctx, app)
    }

    /// Pressed and let go (without the release egui takes the next press for a repeat).
    fn enter() -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }).to_vec()
    }

    /// Press Enter in the channel box (0) or the reply box (1).
    fn press(ctx: &egui::Context, app: &mut App, b: usize) {
        let id = app.boxes.ids[b].unwrap();
        ctx.memory_mut(|m| m.request_focus(id));
        frame(app, vec![]);
        frame(app, enter());
    }

    fn draft(app: &mut App, b: usize) -> &mut String {
        if b == 0 { &mut app.draft } else { &mut app.thread.as_mut().unwrap().draft }
    }

    #[test]
    fn channel_wide_mentions_ask_in_a_big_channel_and_send_once_confirmed() {
        for b in [0, 1] {
            let (ctx, mut app) = app();
            let ch = app.current.clone().unwrap();
            if b == 1 {
                let root = app.posts[0].id.clone();
                app.open_thread(root);
                frame(&mut app, vec![]);
            }
            *draft(&mut app, b) = "@all hello".into();
            press(&ctx, &mut app, b);
            assert!(app.mass.open.is_some() && app.any_modal(), "box {b}: asks");
            assert_eq!(draft(&mut app, b), "@all hello", "box {b}: the text stays");
            app.on_burn_info(ch.clone(), 6, None);
            frame(&mut app, vec![]);
            assert!(app.mass.open.as_ref().is_some_and(massmention::Mass::open), "box {b}: more than five waits for me");
            app.mass.open = None; // Cancel
            frame(&mut app, vec![]);
            assert_eq!(draft(&mut app, b), "@all hello");
            press(&ctx, &mut app, b);
            app.on_burn_info(ch.clone(), 5, None); // small: goes without a question
            frame(&mut app, vec![]);
            assert!(app.mass.open.is_none() && draft(&mut app, b).is_empty(), "box {b}: sent");
            *draft(&mut app, b) = "@all next".into();
            press(&ctx, &mut app, b);
            assert!(app.mass.open.is_none() && draft(&mut app, b).is_empty(), "box {b}: known to be small, no dialog at all");
            app.caps.confirm_mentions = false;
            *draft(&mut app, b) = "@all again".into();
            press(&ctx, &mut app, b);
            assert!(app.mass.open.is_none() && draft(&mut app, b).is_empty(), "box {b}: setting off");
        }
    }

    /// Frames as an assistive technology sees them; returns the node id of the dialog's "Send" button (mid-window, unlike the boxes' own), if it is up.
    fn send_button(ctx: &egui::Context, app: &mut App) -> Option<egui::accesskit::NodeId> {
        ctx.enable_accesskit();
        let mut found = None;
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            if let Some(u) = out.platform_output.accesskit_update {
                found = u.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Send") && n.bounds().is_some_and(|b| b.y0 < 600.0)).map(|(id, _)| *id).or(found);
            }
        }
        found
    }

    #[test]
    fn the_dialog_buttons_send_exactly_once_or_keep_the_text() {
        for b in [0, 1] {
            let (ctx, mut app) = app();
            let ch = app.current.clone().unwrap();
            if b == 1 {
                let root = app.posts[0].id.clone();
                app.open_thread(root);
                frame(&mut app, vec![]);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            app.tx = tx;
            let sends = || rx.try_iter().filter(|c| matches!(c, Cmd::Send { .. })).count();
            let focused = |ctx: &egui::Context, app: &App| ctx.memory(|m| m.focused()) == app.boxes.ids[b];

            // Esc, and a second Enter right after the dialog opened, send nothing
            *draft(&mut app, b) = "@all hello".into();
            press(&ctx, &mut app, b);
            app.on_burn_info(ch.clone(), 6, None);
            frame(&mut app, enter());
            frame(&mut app, vec![]);
            assert!(app.mass.open.as_ref().is_some_and(massmention::Mass::open), "box {b}: a double Enter must not confirm");
            let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            frame(&mut app, vec![esc]);
            frame(&mut app, vec![]);
            assert!(app.mass.open.is_none(), "box {b}: Esc");
            assert!(focused(&ctx, &app), "box {b}: Esc focus {:?}", ctx.memory(|m| m.focused()));
            assert_eq!((draft(&mut app, b).as_str(), sends()), ("@all hello", 0));

            // the Send button sends once
            press(&ctx, &mut app, b);
            app.on_burn_info(ch.clone(), 6, None);
            let target = send_button(&ctx, &mut app).expect("a Send button");
            let click = egui::accesskit::ActionRequest { action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT, target_node: target, data: None };
            frame(&mut app, vec![egui::Event::AccessKitActionRequest(click)]);
            for _ in 0..3 {
                frame(&mut app, vec![]);
            }
            let state = (app.mass.open.as_ref().map(|m| m.ok), draft(&mut app, b).clone(), ctx.memory(|m| m.focused()), app.boxes.ids[b]);
            assert!(app.mass.open.is_none() && draft(&mut app, b).is_empty() && focused(&ctx, &app), "box {b}: sent {state:?}");
            assert_eq!(sends(), 1, "box {b}");

            // five members: goes by itself, the box keeps the focus
            *draft(&mut app, b) = "@all small".into();
            press(&ctx, &mut app, b);
            frame(&mut app, vec![]);
            app.on_burn_info(ch.clone(), 5, None);
            for _ in 0..3 {
                frame(&mut app, vec![]);
            }
            assert!(focused(&ctx, &app), "box {b}: focus after an automatic send");
            assert_eq!(sends(), 1, "box {b}");
        }
    }

    #[test]
    fn a_parent_id_cannot_put_typing_under_another_channel_or_thread() {
        let (_, mut app) = app();
        let ch = app.current.clone().unwrap();
        let root = app.posts[0].id.clone();
        app.open_thread(root.clone());
        frame(&mut app, vec![]);
        // sent from another channel, naming this channel, or this thread, as its parent
        for parent in [&ch, &root] {
            app.on_typing(typing_scope("elsewhere", parent), "u-bob".into(), std::time::Instant::now());
        }
        assert!(app.typing_text(Some(&ch)).is_empty());
        assert!(app.typing_text(Some(&typing_scope(&ch, &root))).is_empty());
    }

    #[test]
    fn me_and_shrug_ask_other_commands_do_not() {
        for (text, asks) in [("/me @all waves", true), ("/shrug @here ok", true), ("/SHRUG @channel ok", true), ("/echo @all ok", false), ("/usr/bin @all ok", true)] {
            let (ctx, mut app) = app();
            app.draft = text.into();
            press(&ctx, &mut app, 0);
            assert_eq!(app.mass.open.is_some(), asks, "{text}");
        }
    }

    #[test]
    fn a_command_is_refused_while_priority_or_burn_is_on() {
        for burn in [true, false] {
            let (ctx, mut app) = app();
            let ch = app.current.clone().unwrap();
            (app.caps.burn, app.caps.priority) = (true, true);
            app.send.switch_box(&ch);
            app.send.opts.burn = burn;
            if !burn {
                app.send.opts.prio.level = priority::Level::Urgent;
            }
            let opts = app.send.opts.clone();
            app.draft = "/me @all waves".into();
            press(&ctx, &mut app, 0);
            assert!(app.status.starts_with("A command cannot use") && app.mass.open.is_none() && app.send.unsent.is_empty());
            assert!(app.draft == "/me @all waves" && app.send.opts == opts, "text and chips stay");
        }
    }

    #[test]
    fn a_direct_message_is_never_asked_about() {
        let (ctx, mut app) = app();
        let ch = app.current.clone().unwrap();
        app.channels.iter_mut().find(|c| c.id == ch).unwrap().kind = "D".into();
        app.draft = "@all hello".into();
        press(&ctx, &mut app, 0);
        assert!(app.mass.open.is_none() && app.draft.is_empty());
    }

    #[test]
    fn attachments_and_priority_survive_cancel() {
        let (ctx, mut app) = app();
        let ch = app.current.clone().unwrap();
        app.caps.priority = true;
        app.send.switch_box(&ch);
        app.send.opts.prio.level = priority::Level::Urgent;
        let opts = app.send.opts.clone();
        app.attach.open.push(Att { path: "x".into(), name: "x".into(), size: 1, uid: 1, channel: ch.clone(), up: attach::Up::Done("f1".into()), since: None, attempt: 0, thumb: None });
        app.draft = "@all hello".into();
        press(&ctx, &mut app, 0);
        assert!(app.mass.open.is_some());
        frame(&mut app, vec![]);
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, vec![esc]);
        frame(&mut app, vec![]);
        assert!(app.mass.open.is_none());
        assert_eq!((app.draft.as_str(), app.attach.open.len()), ("@all hello", 1));
        assert!(app.send.opts == opts, "priority kept");
    }

    #[test]
    fn a_question_is_dropped_when_its_box_goes_away() {
        let (ctx, mut app) = app();
        app.draft = "@here now".into();
        press(&ctx, &mut app, 0);
        assert!(app.mass.open.is_some());
        app.current = Some("elsewhere".into());
        frame(&mut app, vec![]);
        assert!(app.mass.open.is_none() && app.draft == "@here now");
    }

    #[test]
    fn typing_in_a_thread_and_in_its_channel_are_kept_apart() {
        let (_, mut app) = app();
        let ch = app.current.clone().unwrap();
        app.on_typing(ch.clone(), "u-ann".into(), std::time::Instant::now());
        app.on_typing(typing_scope(&ch, "root1"), "u-bob".into(), std::time::Instant::now());
        frame(&mut app, vec![]);
        assert!(app.typing_text(Some(&ch)).ends_with("is typing…") && app.typing_text(Some(&typing_scope(&ch, "root1"))).ends_with("is typing…"));
        let reply: Post = serde_json::from_value(serde_json::json!({"id": "p9", "channel_id": ch, "root_id": "root1", "user_id": "u-bob", "message": "hi", "create_at": 1})).unwrap();
        app.on_posted(reply, None);
        assert!(app.typing_text(Some(&typing_scope(&ch, "root1"))).is_empty(), "the reply ends it");
        assert!(!app.typing_text(Some(&ch)).is_empty(), "the channel line stays");
    }
}
