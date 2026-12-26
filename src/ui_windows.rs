// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The modal windows and dialogs that `App::main_ui` draws on top of the panels.

use super::*;

impl App {
    /// The viewer, player, dialogs, settings and pickers, drawn before the panels' actions are applied.
    pub(crate) fn windows_early(&mut self, ui: &mut egui::Ui) {
        self.show_viewer(ui);
        self.show_player(ui);
        self.show_youtube(ui);
        for url in embeds::take_retries(ui.ctx()) {
            embeds::forget(&url, &mut self.pics.files, &mut self.pics.preview_ok.borrow_mut()); // "Try again" on a preview picture
        }
        self.show_post_confirm(ui);
        self.show_post_dlg(ui);
        self.show_history(ui);
        self.show_notif_dialog(ui);
        self.show_cat_dialog(ui);
        self.link_confirm_ui(ui);
        self.show_admin(ui);
        self.settings_window(ui);
        if self.cats.active() {
            self.cats_watch_channels();
        }
        self.chan_confirm_ui(ui);
        self.team_confirm_ui(ui);
        self.mass_ui(ui);
        self.show_picker(ui);
        self.show_emoji_manage(ui);
    }

    /// The Settings window, and what a change in it sets going (preferences, categories).
    pub(crate) fn settings_window(&mut self, ui: &mut egui::Ui) {
        if let Some(mut tab) = self.settings_open {
            let before = self.settings.clone();
            let o = settings::show(ui, &mut self.settings, &mut tab, &settings::Account { me: self.me.as_ref(), saving: self.sp.notify_busy, no_push: self.caps.no_push, no_email: self.caps.no_email });
            let (changed, close) = (o.changed, o.close);
            // the demo writes nothing outside itself
            if before.start_at_login != self.settings.start_at_login && self.demo.is_none() && let Err(e) = autostart::set(self.settings.start_at_login) {
                self.settings.start_at_login = before.start_at_login;
                self.status = format!("Start at login: {e}");
            }
            self.settings_open = if close { None } else { Some(tab) };
            if o.security {
                self.settings_open = None;
                self.open_security();
            }
            if let Some((k, v)) = o.notify {
                self.patch_notify(k, &v);
            }
            self.latex_switched(&before);
            self.offline_switched(&before);
            if changed {
                self.write_prefs(serverprefs::diff(&before, &self.settings));
                if let Err(e) = self.config(&self.server).save() {
                    self.status = e;
                }
            }
            if changed && !self.settings.server_categories {
                if self.cats.busy() {
                    self.status = "Sidebar categories are off. Changes not yet sent to the server were dropped.".into();
                }
                self.reload_favs(); // the Favorites category no longer speaks for them: read the preference again
                self.cats.reset(); // turned off: back to the app's own grouping at once, answers still on the way are dropped
            } else if changed && !self.cats.active() {
                self.cats_request();
            }
        }
    }

    /// The switch for LaTeX formulas may have changed: `$...$` in messages is then prepared differently.
    pub(crate) fn latex_switched(&mut self, before: &settings::Settings) {
        if before.show_latex != self.settings.show_latex {
            self.prepared.borrow_mut().clear();
            latex::scrub(&self.ctx);
        }
    }

    /// The windows opened from the sidebar and the shortcuts, drawn last so they sit on top.
    pub(crate) fn windows_late(&mut self, ui: &mut egui::Ui) {
        self.switcher_ui(ui);
        self.search_ui(ui);
        self.about_ui(ui);
        self.chans_ui(ui);
        self.join_link_ui(ui);
        self.elsewhere_ui(ui);
        self.dm_ui(ui);
        self.teams_ui(ui);
        self.team_dlg_ui(ui);
        self.details_ui(ui);
        self.files_ui(ui);
        self.bookmark_dialog(ui);
        self.threads_ui(ui);
        self.profile_ui(ui);
        self.security_ui(ui);
        self.interact_ui(ui);
    }
}
