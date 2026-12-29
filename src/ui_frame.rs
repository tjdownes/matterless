// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The frame that `App::main_ui` draws: what it does first, the shortcut keys, and `FrameActs`, what the panels pass to each other.

use super::*;

/// What the panels of one frame ask for, and what they pass to each other. Filled while the panels are drawn (egui hands out no `&mut self`
/// inside a panel) and applied afterwards, in the order of `main_ui`.
#[derive(Default)]
pub(crate) struct FrameActs {
    /// The line about a draft changed on another device: its key, and whether to restore my text (else it was dismissed).
    pub draft_note: Option<(draftsync::BoxKey, draftsync::NoteAct)>,
    pub pick_team: Option<usize>,
    pub team_menu_act: Option<(usize, teams::MenuAct)>,
    pub ask_role: Option<usize>,
    /// A team dropped or moved on the rail: (team id, slot).
    pub move_team: Option<(String, usize)>,
    pub sign_out: bool,
    pub unsent: Option<crate::outbox::Act>,
    pub toggle_alerts: bool,
    pub open_chans: bool,
    pub open_dm: bool,
    pub open_pinned: bool,
    pub open_files: bool,
    pub open_details: bool,
    /// "Add … bookmark" from the channel's menu (true: a file).
    pub add_bookmark: Option<bool>,
    /// The profile card of this person (the header of a direct message).
    pub open_profile: Option<String>,
    pub open_saved: bool,
    pub open_threads: bool,
    pub open_mentions: bool,
    pub toggle_drafts: bool,
    /// The clock button of a box: (channel, thread root or "").
    pub schedule: Option<(String, String)>,
    pub sched: Option<crate::scheduled::Side>,
    pub delete_draft: Option<String>,
    pub ask_leave: Option<bool>,
    pub pick_channel: Option<String>,
    pub toggle_fav: Option<String>,
    pub toggle_muted: Option<String>,
    pub open_notif: Option<String>,
    pub cat_act: Option<categories::CatAct>,
    pub row_act: Option<rowmenu::RowAct>,
    pub sec_act: Option<rowmenu::SecAct>,
    pub plus_act: Option<channels::Plus>,
    /// Users whose names the rows drew without knowing them.
    pub ask: Vec<String>,
    pub open_thread: Option<String>,
    pub view_image: Option<FileInfo>,
    pub play_video: Option<FileInfo>,
    pub actions: Vec<PostAction>,
    pub close_thread: bool,
    pub toggle_follow: Option<String>,
    pub load_older: bool,
    pub load_newer: bool,
    pub to_latest: bool,
    pub reply: Option<(String, String, String, Vec<Att>)>,
    pub earlier_replies: bool,
    /// Thread reply box: the choice taken from the list, the word at the cursor, the box's id and whether it has the focus.
    pub th_accept: Option<usize>,
    pub th_word: Option<Word>,
    pub th_id: Option<egui::Id>,
    pub th_focus: bool,
    /// I typed in the reply box: (channel, thread root).
    pub thread_typing: Option<(String, String)>,
    pub thread_pick: Option<(String, String)>,
    pub retry: Vec<u64>,
    /// The emoji button of a box was pressed (true: the thread box).
    pub emoji_into: Option<bool>,
    pub toggle_format: bool,
    pub thread_note: Option<&'static str>,
    pub thread_focus: bool,
    pub composer_focus: bool,
    /// The modal state at the start of the panels.
    pub any_modal: bool,
    /// The open channel's title (None: no channel) and, for a public or private one, what leaving or archiving it needs.
    pub title: Option<String>,
    pub leavable: Option<(String, String, bool)>,
}

/// A new press of Esc, with the modifiers it was pressed with (a key held after closing a window or menu must not go on to do more).
pub(crate) fn esc_press(ui: &egui::Ui) -> Option<egui::Modifiers> {
    ui.input(|i| i.events.iter().find_map(|e| match e {
        egui::Event::Key { key: egui::Key::Escape, pressed: true, repeat: false, modifiers, .. } => Some(*modifiers),
        _ => None,
    }))
}

impl App {
    /// The start of a frame: events, ticks, window title, theme and zoom, the boot timeout.
    pub(crate) fn frame_start(&mut self, ui: &mut egui::Ui) {
        self.frame += 1;
        self.now = ui.input(|i| i.time);
        self.window_focused = ui.input(|i| i.focused);
        self.drain();
        self.chan_refetch_tick(ui.ctx());
        self.refresh_known();
        self.jump_tick();
        self.threads_tick();
        self.picture_retry_tick();
        self.teams_tick();
        if self.chan.refresh && self.now - self.chan.refreshed_at > 5.0 {
            self.chan.refresh = false;
            self.chan.refreshed_at = self.now;
            if let Some(t) = self.team_id().map(String::from) {
                self.cmd(Cmd::Channels(t));
            }
        }
        if self.chan.refresh {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // wake up to retry the throttled refresh
        }
        // Before the login early-return, so signing out resets the title and badge instead of leaking the count.
        self.update_badge(ui.ctx());
        self.sweep_burns(ui.ctx());
        let looks = self.looks();
        let schemes = match self.applied_theme {
            Some((l, schemes)) if l == looks => schemes,
            _ => {
                let of = looks.map(|(theme, custom_theme)| settings::Settings { theme, custom_theme, ..Default::default() });
                // "system" is left to egui, which follows the OS while running (a fixed theme would also hide from it what the OS has)
                ui.ctx().set_theme(if looks[0] == looks[1] { of[0].theme_preference() } else { egui::ThemePreference::System });
                set_visuals(ui.ctx(), &of)
            }
        };
        self.applied_theme = Some((looks, schemes));
        settings::set_scheme(schemes[(ui.ctx().theme() == egui::Theme::Light) as usize]);
        settings::set_still(self.settings.still_images);
        motion::set_reduced(self.settings.reduce_motion || osprefs::reduced());
        motion::apply_style(ui.ctx());
        // The screen being shown fades in when it changes (splash -> main, login <-> main).
        let screen = if self.boot.splash() { 0 } else if !self.logged_in { 1 } else { 2 };
        ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_screen"), screen, motion::SLOW));
        settings::set_view(&self.settings);
        dates::choose(self.me.as_ref().and_then(|m| m.timezone.chosen.as_ref()));
        latex::tick(ui.ctx(), false);
        embeds::set_direct_auto(!self.settings.ask_before_direct_pictures);
        // "ask before loading from other sites" switches the lookups off too
        social::set_on(!self.settings.no_social_previews && !self.settings.ask_before_direct_pictures);
        // The setting (with the system's text size) is the only zoom (egui's Cmd+/- zoom is off, see `setup`), so it is compared with what egui has, not with the last choice.
        let system = if self.settings.ignore_system_text { 1.0 } else { osprefs::text_scale() };
        let zoom = osprefs::zoom(self.settings.text_size.zoom(), system, ui.ctx().content_rect().size() * ui.ctx().zoom_factor());
        if (ui.ctx().zoom_factor() - zoom).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(zoom);
        }
        if let Some(sso::Step::Waiting(a)) = &self.login.sso {
            let now = std::time::Instant::now();
            if a.expired(now, std::time::SystemTime::now()) {
                self.login.sso = None;
                self.status = "The browser sign-in timed out. Start it again.".into();
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        if let Some(why) = self.boot.tick(self.now) {
            self.give_up_restore(match why {
                boot::GaveUp::Keychain => "Waiting for the keychain timed out. Log in below, or unlock the keychain and restart matterless.".to_string(),
                boot::GaveUp::Host => format!("Could not reach {}: no answer.", boot_host(&self.login.url)),
            });
        }
    }

    /// The window-wide keys (settings, search, jump, channel and team stepping), taken only while no modal window has the keyboard.
    pub(crate) fn shortcuts(&mut self, ui: &mut egui::Ui) {
        // the quick switcher leaves the Admin console (which may ask first)
        if self.chat_hidden() && !self.over_admin() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::K, pressed: true, modifiers: m, .. } if m.command && !m.alt && !m.shift))) {
            self.leave_admin(true);
        }
        let other_modal = self.windows_over_lists() || self.pins_modal() || self.media.yt.is_some();
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.find.open.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.settings_open = if self.settings_open.is_some() { None } else { Some(settings::Tab::default()) };
        }
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.find.open.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash)) {
            self.settings_open = Some(settings::Tab::Shortcuts);
        }
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F)) {
            self.find.open = Some(PostSearch::default());
        }
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::L)) {
            self.open_chans();
        }
        // (Ctrl+Shift+K is the message box's link button off the Mac: there it works only while no text box has the focus)
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::K)) {
            self.open_dm();
        }
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S)) {
            self.open_saved();
        }
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::T)) {
            self.open_threads();
        }
        // Cmd+Shift+A, Cmd+Shift+M, Cmd+Shift+E, Cmd+U, Cmd+. (the web client's keys)
        let free = !other_modal && self.switcher.is_none() && self.find.open.is_none();
        let cmd = egui::Modifiers::COMMAND;
        let shifted = cmd | egui::Modifiers::SHIFT;
        let in_reply = self.thread.is_some() && self.boxes.ids[1].is_some() && ui.memory(|m| m.focused()) == self.boxes.ids[1];
        if free {
            self.nav_keys(ui, in_reply);
        }
        if (self.settings_modal() || free) && ui.input_mut(|i| i.consume_key(shifted, egui::Key::A)) {
            self.settings_open = if self.settings_open.is_some() { None } else { Some(settings::Tab::default()) };
        }
        if free && ui.input_mut(|i| i.consume_key(shifted, egui::Key::M)) {
            self.open_mentions();
        }
        // (Ctrl+Shift+E is the message box's inline code button off the Mac, like Ctrl+Shift+K)
        if free && self.current.is_some() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(shifted, egui::Key::E)) {
            self.picker = Some((PickFor::Box { thread: in_reply }, String::new(), true));
        }
        // (exactly Cmd: consume_key alone would also take Cmd+Shift+U, which is left to the system while typing off the Mac)
        // (not while a message is being edited: files would join the next message, not that one)
        if free && self.edit.open.borrow().is_none() && ui.input_mut(|i| !i.modifiers.shift && !i.modifiers.alt && i.consume_key(cmd, egui::Key::U)) {
            let dest = match &self.thread {
                Some(th) if in_reply => Some(Dest::Thread(th.root.clone(), th.channel.clone())),
                _ => self.current.clone().map(Dest::Channel),
            };
            if let Some(dest) = dest {
                self.attach.pickers += 1;
                attach::pick(ui.ctx(), &self.attach_tx, dest);
            }
        }
        if free && ui.input_mut(|i| !i.modifiers.shift && !i.modifiers.alt && i.consume_key(cmd, egui::Key::Period)) {
            self.toggle_thread();
        }
        // (Ctrl+Shift+U is the IBus/GTK unicode chord: off the Mac it works only while no text box has the focus)
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && !self.teams.is_empty() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::U)) {
            self.unread_only = !self.unread_only;
        }
        let other_modal = other_modal || self.find.open.is_some();
        if !other_modal && self.switcher.is_none() {
            let (up, down, shift) = ui.input_mut(|i| {
                let shift = i.modifiers.shift;
                let m = if shift { egui::Modifiers::ALT | egui::Modifiers::SHIFT } else { egui::Modifiers::ALT };
                (i.consume_key(m, egui::Key::ArrowUp), i.consume_key(m, egui::Key::ArrowDown), shift)
            });
            if up || down {
                self.step_channel(down, shift);
            }
        }
        if !other_modal && self.switcher.is_none() && self.find.open.is_none() && let Some(i) = self.team_shortcut(ui) {
            self.select_team(i);
        }
        if !other_modal && ui.input_mut(|i| !i.modifiers.alt && !i.modifiers.shift && i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) { // (Cmd+Alt+K / Ctrl+Shift+K is the link button)
            self.switcher = if self.switcher.is_some() { None } else { Some(Switcher::default()) };
        }
    }

    /// Cmd+.: close the open thread, or reopen the one last closed in this channel.
    fn toggle_thread(&mut self) {
        if let Some(th) = &self.thread {
            // an edit of one of its messages would be left without a box: put the text away first
            if self.edit.open.borrow().as_ref().is_some_and(|(id, ..)| th.posts.iter().any(|p| p.id == *id)) {
                self.drop_editor();
            }
            self.close_thread();
        } else if let Some((channel, root)) = self.panel.last.clone() && self.current.as_ref() == Some(&channel) {
            self.open_thread(root);
            self.panel.focus = true;
        }
    }

    /// Does something else own Esc this frame? Asked before the panels draw: a menu or list that Esc closes is gone afterwards.
    pub(crate) fn esc_taken(&self, ctx: &egui::Context) -> bool {
        self.any_modal() || self.comp.open.is_some() || self.edit.open.borrow().is_some() || egui::Popup::is_any_open(ctx) || egui::DragAndDrop::has_any_payload(ctx)
    }

    /// Esc marks the open channel read, Shift+Esc everything in the team. Run after the panels, so whoever used the key has taken it.
    pub(crate) fn escape_keys(&mut self, ui: &mut egui::Ui, taken: bool) {
        if taken {
            return;
        }
        let Some(m) = esc_press(ui).filter(|m| !m.alt && !m.command && !m.ctrl) else { return };
        if m.shift {
            self.ask_read_all();
        } else {
            self.mark_current_read();
        }
    }

    /// The "connection lost" bar and the screen-reader announcement of the open channel.
    pub(crate) fn banners(&mut self, ui: &mut egui::Ui) {
        self.update_banner(ui);
        let copy = self.copy_line();
        if copy.is_some() || self.offline.unverified || desktop::connection_lost(self.ws_fails) {
            egui::Panel::top("offline")
                .exact_size(32.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(pal().warn_bg).stroke(Stroke::new(1.0, pal().warn_border)))
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        let r = ui.label(RichText::new(copy.as_deref().unwrap_or("Connection lost, retrying…")).size(13.0).color(pal().warn_text));
                        a11y::live(&r, ui.ctx(), egui::accesskit::Live::Assertive);
                    });
                });
        }
        if self.on_screen(&self.announce.0) {
            a11y::announce(ui, &self.announce.1); // (only for the channel that is open: a stale line is never read after a switch)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.main_ui(ui)).textures_delta.clear();
    }

    fn press(app: &mut App, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
        frame(app, ctx, vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        frame(app, ctx, vec![egui::Event::ModifiersChanged(Default::default()), egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() }]);
        frame(app, ctx, vec![]);
    }

    /// eframe calls `logic` alone, outside a pass, when the system withholds the frame it was asked for.
    #[test]
    fn events_are_read_while_no_frame_is_drawn_and_only_then_outside_the_frame() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frame(&mut app, &ctx, vec![]); // signed in
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        (app.rx, app.events) = (rx, worker::Out(tx, ctx.clone(), None));
        let drawn = |app: &mut App| ctx.run_ui(egui::RawInput::default(), |ui| {
            app.events.send(Evt::Typing("c".into(), "u".into(), std::time::Instant::now()));
            app.unseen_tick(ui.ctx());
            assert!(app.rx.try_recv().is_ok(), "a drawn frame reads the events itself");
        }).textures_delta.clear();
        drawn(&mut app);
        drawn(&mut app);
        let out = app.events.clone();
        // more answers than there is room for: their thread waits
        let answers = std::thread::spawn(move || (0..5).for_each(|i| out.send(Evt::Names(vec![(format!("n{i}"), "x".into())]))));
        let started = std::time::Instant::now();
        while !answers.is_finished() && started.elapsed().as_secs() < 10 {
            let _ = ctx.run_logic(&egui::RawInput { focused: true, ..Default::default() }, |ctx| app.unseen_tick(ctx));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(answers.is_finished(), "the threads do not wait for a frame");
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.unseen_tick(ctx));
        assert!((0..5).all(|i| app.names.contains_key(&format!("n{i}"))), "nothing is lost");
        drawn(&mut app);
    }

    /// egui runs a frame again after `request_discard`, with the time of the first pass.
    #[test]
    fn a_second_pass_of_a_drawn_frame_is_not_a_withheld_one() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frame(&mut app, &ctx, vec![]);
        let mut passes = 0;
        for time in [5.0, 6.0] {
            app.events.send(Evt::Names(vec![("n".into(), "x".into())]));
            ctx.run_ui(egui::RawInput { time: Some(time), focused: true, ..Default::default() }, |ui| {
                app.window_focused = true;
                app.unseen_tick(ui.ctx());
                assert!(!app.names.contains_key("n") && app.window_focused && !app.tray.withheld);
                passes += 1;
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("test");
                }
            }).textures_delta.clear();
        }
        assert_eq!(passes, 4);
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.unseen_tick(ctx));
        assert!(app.names.contains_key("n") && app.tray.withheld);
    }

    #[test]
    fn what_arrives_while_the_frame_is_withheld_is_told_and_read_when_one_is_drawn() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frame(&mut app, &ctx, vec![]);
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        app.alerts = true;
        app.unread.remove(demo::MAIN);
        app.last_notified.clear();
        let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(ch) if ch == demo::MAIN)).count();
        let logic = |app: &mut App| {
            app.unseen_tick(&ctx);
            app.tray_tick(&ctx);
        };
        let input = || egui::RawInput { focused: true, ..Default::default() };
        let drawn = |app: &mut App| ctx.run_ui(input(), |_| logic(app)).textures_delta.clear();
        let withheld = |app: &mut App| drop(ctx.run_logic(&input(), |_| logic(app)));
        drawn(&mut app);
        withheld(&mut app);
        drawn(&mut app);
        assert_eq!(reads(), 0, "nothing came");
        let mut post: Post = serde_json::from_value(serde_json::json!({"id": "new1", "user_id": "u9", "channel_id": demo::MAIN, "message": "hello", "create_at": i64::MAX})).unwrap();
        post.names = vec![app.my_id().into()];
        app.events.send(Evt::PostedLive(post, "O".into()));
        withheld(&mut app);
        withheld(&mut app);
        assert_eq!((reads(), app.unread.get(demo::MAIN).copied()), (0, Some((1, 1))));
        assert!(app.last_notified.contains_key(demo::MAIN), "also with the keyboard in the window");
        drawn(&mut app);
        assert_eq!((reads(), app.unread.get(demo::MAIN)), (1, None));
        drawn(&mut app);
        assert_eq!(reads(), 0);
    }

    #[test]
    fn closing_a_window_returns_the_keyboard_to_the_message_box() {
        use egui::{Key, Modifiers as M};
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
        press(&mut app, &ctx, Key::A, M::COMMAND | M::SHIFT);
        assert!(app.settings_open.is_some());
        press(&mut app, &ctx, Key::Escape, M::NONE);
        assert!(app.settings_open.is_none());
        assert_eq!(ctx.memory(|m| m.focused()), app.boxes.ids[0]);
    }

    #[test]
    fn a_team_move_needs_the_saved_order_and_a_failed_save_goes_back() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ids = |app: &App| app.teams.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let before = ids(&app);
        let last = before.last().unwrap().clone();
        assert!(before.len() > 1);
        let open = app.team_id().map(String::from);

        app.team_state.order = None; // the read failed
        app.move_team(&last, 0);
        assert_eq!(ids(&app), before);
        assert!(!sent.try_iter().any(|c| matches!(c, Cmd::TeamsOrder { .. })));

        app.team_state.order = Some(before.join(","));
        app.login.busy = true; // something else is in flight
        app.move_team(&last, 0);
        assert_eq!(ids(&app)[0], last);
        let order = sent.try_iter().find_map(|c| match c {
            Cmd::TeamsOrder { order, .. } => Some(order),
            _ => None,
        });
        app.on_team_order_saved(order.unwrap(), Some("offline".into()));
        assert_eq!(ids(&app), before);
        assert_eq!(app.team_id().map(String::from), open);
        assert!(app.status.contains("offline") && app.login.busy);

        // another device moved it
        app.on_prefs_live(vec![serde_json::json!({"category": "teams_order", "name": "", "value": last})], false);
        assert_eq!(ids(&app)[0], last);
    }

    #[test]
    fn a_held_esc_does_nothing_and_mark_all_is_capped() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
        let esc = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        let here = app.current.clone().unwrap();
        frame(&mut app, &ctx, esc());
        app.unread.insert(here.clone(), (1, 0));
        frame(&mut app, &ctx, esc()); // no release in between: egui marks it a repeat
        assert!(app.unread.contains_key(&here));

        *app.unread = (0..250).map(|n| (format!("{n:026}"), (1, 0))).collect();
        let team = app.team_id().unwrap().to_string();
        app.read_all(&team);
        assert_eq!(app.unread.len(), 50);
        assert_eq!(app.status, crate::rowmenu::read_status(200, 250));
    }

    #[test]
    fn esc_shift_up_and_cmd_period() {
        use egui::{Key, Modifiers as M};
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(_))).count();
        let here = app.current.clone().unwrap();

        // Esc closes the switcher and nothing else; the next one marks the channel read; with nothing unread it sends nothing
        app.unread.insert(here.clone(), (2, 0));
        press(&mut app, &ctx, Key::K, M::COMMAND);
        press(&mut app, &ctx, Key::Escape, M::NONE);
        assert!(app.switcher.is_none() && app.unread.contains_key(&here));
        press(&mut app, &ctx, Key::Escape, M::NONE);
        assert!(!app.unread.contains_key(&here));
        assert_eq!(reads(), 1);
        press(&mut app, &ctx, Key::Escape, M::NONE);
        assert_eq!(reads(), 0);

        // Shift+Esc asks first; Esc on the question changes nothing
        app.unread.insert("other".into(), (1, 0));
        press(&mut app, &ctx, Key::Escape, M::SHIFT);
        assert!(app.rows.confirm_all.is_some());
        press(&mut app, &ctx, Key::Escape, M::NONE);
        assert!(app.rows.confirm_all.is_none() && app.unread.contains_key("other"));
        let team = app.team_id().unwrap().to_string();
        app.read_all("another team");
        assert!(app.unread.contains_key("other"));
        app.read_all(&team);
        assert!(app.unread.is_empty());

        // Shift+Up in the empty box opens a thread with the reply box focused; Cmd+. closes it and reopens it
        let composer = app.boxes.ids[0].unwrap();
        ctx.memory_mut(|m| m.request_focus(composer));
        frame(&mut app, &ctx, vec![]);
        press(&mut app, &ctx, Key::ArrowUp, M::SHIFT);
        let root = app.thread.as_ref().expect("a thread opened").root.clone();
        assert_eq!(ctx.memory(|m| m.focused()), app.boxes.ids[1]);
        assert!(app.edit.open.borrow().is_none(), "Shift+Up is not Up");
        press(&mut app, &ctx, Key::Period, M::COMMAND);
        assert!(app.thread.is_none());
        press(&mut app, &ctx, Key::Period, M::COMMAND);
        assert_eq!(app.thread.as_ref().map(|t| t.root.clone()), Some(root));

        // the web client's keys
        press(&mut app, &ctx, Key::A, M::COMMAND | M::SHIFT);
        assert!(app.settings_open.is_some());
        press(&mut app, &ctx, Key::Escape, M::NONE);
        press(&mut app, &ctx, Key::M, M::COMMAND | M::SHIFT);
        assert!(app.find.open.is_some());
    }
}
