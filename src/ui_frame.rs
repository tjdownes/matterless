// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The frame that `App::main_ui` draws: what it does first, the shortcut keys, and `FrameActs`, what the panels pass to each other.

use super::*;

/// What the panels of one frame ask for, and what they pass to each other. Filled while the panels are drawn (egui hands out no `&mut self`
/// inside a panel) and applied afterwards, in the order of `main_ui`.
#[derive(Default)]
pub(crate) struct FrameActs {
    pub pick_team: Option<usize>,
    pub team_menu_act: Option<(usize, teams::MenuAct)>,
    pub ask_role: Option<usize>,
    pub sign_out: bool,
    pub toggle_alerts: bool,
    pub open_chans: bool,
    pub open_dm: bool,
    pub open_pinned: bool,
    pub open_files: bool,
    pub open_details: bool,
    pub open_saved: bool,
    pub open_threads: bool,
    pub open_mentions: bool,
    pub toggle_drafts: bool,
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
    pub reply: Option<(String, String, String, Vec<Att>)>,
    pub earlier_replies: Option<(String, usize)>,
    /// Thread reply box: the choice taken from the list, the word at the cursor, the box's id and whether it has the focus.
    pub th_accept: Option<usize>,
    pub th_word: Option<Word>,
    pub th_id: Option<egui::Id>,
    pub th_focus: bool,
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
        self.teams_tick();
        if self.refresh_channels && self.now - self.refreshed_at > 5.0 {
            self.refresh_channels = false;
            self.refreshed_at = self.now;
            if let Some(t) = self.team_id().map(String::from) {
                self.cmd(Cmd::Channels(t));
            }
        }
        if self.refresh_channels {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // wake up to retry the throttled refresh
        }
        // Computed before the login early-return, so signing out resets the title instead of leaking the count.
        let mentions_waiting: i64 = if self.logged_in { self.unread.values().map(|u| u.1).sum() } else { 0 };
        let title = if mentions_waiting > 0 { format!("({mentions_waiting}) matterless") } else { "matterless".to_string() };
        if title != self.title {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.update_badge();
        self.sweep_burns(ui.ctx());
        if self.applied_theme != Some(self.settings.theme) {
            self.applied_theme = Some(self.settings.theme);
            ui.ctx().set_theme(self.settings.theme.preference()); // "system" is left to egui, which follows the OS while running
        }
        settings::set_light(ui.ctx().theme() == egui::Theme::Light);
        settings::set_still(self.settings.still_images);
        motion::set_reduced(self.settings.reduce_motion);
        motion::apply_style(ui.ctx());
        // The screen being shown fades in when it changes (splash -> main, login <-> main).
        let screen = if self.boot.splash() { 0 } else if !self.logged_in { 1 } else { 2 };
        ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_screen"), screen, motion::SLOW));
        settings::set_view(&self.settings);
        embeds::set_direct_auto(!self.settings.ask_before_direct_pictures);
        // The setting is the only zoom (egui's Cmd+/- zoom is off, see `setup`), so it is compared with what egui has, not with the last choice.
        if (ui.ctx().zoom_factor() - self.settings.text_size.zoom()).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(self.settings.text_size.zoom());
        }
        if let Some(why) = self.boot.tick(self.now) {
            self.give_up_restore(match why {
                boot::GaveUp::Keychain => "Waiting for the keychain timed out. Log in below, or unlock the keychain and restart matterless.".to_string(),
                boot::GaveUp::Host => format!("Could not reach {}: no answer.", boot_host(&self.url)),
            });
        }
    }

    /// The window-wide keys (settings, search, jump, channel and team stepping), taken only while no modal window has the keyboard.
    pub(crate) fn shortcuts(&mut self, ui: &mut egui::Ui) {
        let other_modal = self.pickers > 0 || self.link_ask.is_some() || self.picker.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.chan_modal() || self.player.is_some() || self.yt.is_some() || self.pins_modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal();
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.search.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.settings_open = if self.settings_open.is_some() { None } else { Some(settings::Tab::default()) };
        }
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.search.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash)) {
            self.settings_open = Some(settings::Tab::Shortcuts);
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F)) {
            self.search = Some(PostSearch::default());
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::L)) {
            self.open_chans();
        }
        // (Ctrl+Shift+K is the message box's link button off the Mac: there it works only while no text box has the focus)
        if !other_modal && self.switcher.is_none() && self.search.is_none() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::K)) {
            self.open_dm();
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S)) {
            self.open_saved();
        }
        // (Ctrl+Shift+U is the IBus/GTK unicode chord: off the Mac it works only while no text box has the focus)
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::U)) {
            self.unread_only = !self.unread_only;
        }
        let other_modal = other_modal || self.search.is_some() || self.chan_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal();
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
        if !other_modal && self.switcher.is_none() && self.search.is_none() && let Some(i) = self.team_shortcut(ui) {
            self.select_team(i);
        }
        if !other_modal && ui.input_mut(|i| !i.modifiers.alt && !i.modifiers.shift && i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) { // (Cmd+Alt+K / Ctrl+Shift+K is the link button)
            self.switcher = if self.switcher.is_some() { None } else { Some(Switcher::default()) };
        }
    }

    /// The "connection lost" bar and the screen-reader announcement of the open channel.
    pub(crate) fn banners(&mut self, ui: &mut egui::Ui) {
        self.update_banner(ui);
        if desktop::connection_lost(self.ws_fails) {
            egui::Panel::top("offline")
                .exact_size(32.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(pal().warn_bg).stroke(Stroke::new(1.0, pal().warn_border)))
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        let r = ui.label(RichText::new("Connection lost, retrying…").size(13.0).color(pal().warn_text));
                        a11y::live(&r, ui.ctx(), egui::accesskit::Live::Assertive);
                    });
                });
        }
        if self.current.as_deref() == Some(self.announce.0.as_str()) {
            a11y::announce(ui, &self.announce.1); // (only for the channel that is open: a stale line is never read after a switch)
        }
    }
}
