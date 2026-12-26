// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events of the session itself: sign-in and its answers, the keychain, a session that ended, a lost connection that came back, a clicked notification,
//! and a send that failed.

use super::*;

impl App {
    /// `set` is `store::token_set`.
    pub(crate) fn on_session(&mut self, server: String, token: String, set: impl FnOnce(&str, &str, bool) -> Result<(), String> + Send + 'static) {
        self.settle_server(Config::load(), &server);
        if self.demo.is_none() {
            self.servers.watch(&self.events);
        }
        if let Err(e) = self.config(&server).save() {
            self.add_status(e);
        }
        if self.stay {
            let (pat, to, old) = (self.token_login, server.clone(), store::Forget::waiting(&server));
            self.change_store(true, move || set(&to, &token, pat).and_then(|()| old.done()));
        } else {
            self.forget_saved(&server);
        }
        self.server = server;
        self.claim_recent_searches();
        self.restore_drafts(); // before the first channel opens: it takes its draft from here
    }

    pub(crate) fn on_sso_options(&mut self, r: Result<(String, Vec<sso::Provider>), String>) {
        if !matches!(self.sso, Some(sso::Step::Asking(_))) {
            return;
        }
        self.sso = None;
        match r {
            Ok((_, list)) if list.is_empty() => self.status = "This server offers no browser sign-in. Use a password or a personal access token.".into(),
            Ok((server, list)) => {
                self.status.clear();
                self.sso = Some(sso::Step::Choose(server, list));
            }
            Err(e) => self.status = e,
        }
    }

    /// A `…/login/desktop` link from outside. Only the answer to the attempt that is waiting signs in; nothing of the link is shown or logged.
    pub(crate) fn on_sso_answer(&mut self, link: &str) {
        let Some(sso::Step::Waiting(a)) = &self.sso else {
            if !self.logged_in {
                self.status = "A sign-in link arrived that no sign-in here is waiting for. Start again below.".into();
            }
            return;
        };
        let Some(code) = a.accept(link, std::time::Instant::now()) else {
            self.status = "Ignored a sign-in link that does not belong to this attempt.".into();
            return; // the real answer may still come
        };
        let url = a.server.clone();
        self.url = url.clone();
        self.busy = true;
        self.status = "signing in…".into();
        (self.use_token, self.token_login) = (false, false);
        let attempt = self.next_gen(); // also ends this attempt: the code is used once
        self.cmd(Cmd::LoginSso { url, code, attempt });
    }

    pub(crate) fn on_stored(&mut self, r: Result<Option<(String, bool)>, String>) {
        if self.boot.phase() != boot::Phase::Restoring {
            return; // the user already chose the form
        }
        match r {
            Ok(Some((token, pat))) => {
                self.busy = true;
                self.status = "signing in…".into();
                self.use_token = pat;
                self.token_login = pat;
                let attempt = self.next_gen();
                self.servers.saved = true;
                self.boot.resume_sent();
                self.cmd(Cmd::Resume { url: self.url.clone(), token, pat, attempt });
            }
            Ok(None) => self.boot.stored(false),
            Err(e) => {
                self.status = e;
                self.boot.failed();
            }
        }
    }

    pub(crate) fn on_resume_failed(&mut self, url: String, error: String, expired: bool, pat: bool, unreachable: bool) {
        self.busy = false;
        self.boot.failed();
        if expired && pat {
            // A personal access token does not expire: 401 means revoked, tokens switched off, or a proxy hiccup.
            // Keep it (Mattermost shows a token only once); entering a new one replaces it.
            self.status = "Your personal access token was rejected: it may have been revoked, or your administrator turned tokens off. Enter a new one to sign in.".into();
        } else if expired {
            self.status = "Your session expired. Please log in again.".into();
            self.forget_saved(&url);
        } else {
            // the saved sign-in is kept
            let what = if unreachable { "reach" } else { "sign in to" };
            self.status = format!("Could not {what} {}: {error}", boot_host(&url));
        }
    }

    /// A message keeps its text in its pending row; a command (`send_id` 0) puts it back in the box.
    pub(crate) fn on_send_failed(&mut self, channel: String, root: String, msg: String, error: String, send_id: u64) {
        if send_id != 0 {
            self.send.in_flight.remove(&send_id);
            // not found: the live event showed that it arrived after all, or it belongs to an earlier sign-in
            if let Some(u) = self.send.unsent.iter_mut().find(|u| u.send_id == send_id) {
                self.status = format!("Message not sent: {error}");
                u.error = Some(error);
            }
            if let Some(warn) = self.send.echo_warn.remove(&send_id) {
                self.status = warn;
            }
            return;
        }
        // Put the text back where it was written; if something new was typed there already, keep both.
        let draft = match self.thread.as_mut() {
            Some(th) if !root.is_empty() && th.root == root => Some(&mut th.draft),
            _ if !root.is_empty() => None, // the thread was closed meanwhile
            _ if self.current.as_deref() == Some(&channel) => Some(&mut self.draft),
            _ => Some(self.drafts.get_or_default(channel)),
        };
        match draft {
            Some(d) => {
                *d = if d.is_empty() { msg } else { format!("{msg}\n{d}") };
                self.status = format!("Message not sent: {error}");
            }
            None => self.status = format!("Reply not sent: {error}. Your text was: {msg}"),
        }
    }

    /// The live connection came up (0) or failed `fails` times in a row.
    pub(crate) fn on_retry(&mut self, fails: u32) {
        self.ws_fails = fails;
        self.drops = self.drops.wrapping_add(u32::from(fails > 0));
    }

    pub(crate) fn on_resync(&mut self) {
        self.drafts_stale();
        // without a channel list there is nothing to compare with: what waited before the start is not "missed"
        if self.missed.is_none() && !self.channels.is_empty() {
            let counts = self.channels.iter().map(|c| (c.id.clone(), (c.total_msg_count, self.unread.get(&c.id).map_or(0, |u| u.1)))).collect();
            self.missed = Some((self.now, counts));
        }
        self.missed_starts();
        self.cmd(Cmd::MyProps); // first: the summary is made by these settings
        self.ask_status();
        self.threads_snapshot();
        self.threads_stale();
        self.sched.stale = true;
        self.bookmarks_resync();
        self.cmd(Cmd::TeamsRefresh);
        self.team_unread_asked = -1000.0;
        self.team_muted.clear();
        self.cats_request();
        self.retry_commands();
        self.custom.reconnected();
        self.flags_resync();
        self.load_prefs();
        self.ask_away();
        self.presence_asked = -1000.0; // events may have been missed: ask again now
        let partners = self.channels.iter().filter(|c| c.kind == "D").filter_map(|c| crate::dm_other(&c.name, self.my_id()));
        let ask = self.cstat.reread(partners);
        if !ask.is_empty() {
            self.cmd(Cmd::CustomStatuses(ask));
        }
        if let Some(t) = self.team_id().map(String::from) {
            self.cmd(Cmd::Channels(t));
        }
        if let Some(ch) = self.current.clone() {
            self.auto_read(&ch); // after `Channels`, so the member list still counts what arrived meanwhile
            // before the page, whose reply counts are without the deleted replies already (0: the channel had no posts, so everything
            // held came since; the server takes a `since` of 0 for none)
            if self.history_known {
                self.cmd(Cmd::Deleted { channel: ch.clone(), since: self.deletes_known.max(1), drops: self.drops });
            } else {
                self.drops_healed = self.drops; // nothing to ask
            }
            self.cmd(Cmd::Posts(ch));
        } else {
            self.drops_healed = self.drops;
        }
        self.fetch_thread();
    }

    pub(crate) fn on_open_channel(&mut self, user: String, channel: String, root: String) {
        // A click on a notification of an earlier sign-in (another account) must do nothing.
        if click_applies(&user, self.my_id()) && (self.channels.iter().any(|c| c.id == channel) || self.away_link(&channel).is_some()) {
            let same = self.current.as_deref() == Some(&channel);
            self.notif.then_thread = None;
            // the window comes up first: it is no longer hidden, so opening a channel reads it
            self.show_window(&self.ctx.clone());
            if self.chat_hidden() {
                // the Admin console leaves (or asks first); with a window over it, the usual refusal
                if self.over_admin() {
                    self.status = "A notification was clicked: close this window first to open that channel.".into();
                } else if self.leave_admin(same) && !same {
                    self.go_to_channel(channel.clone());
                }
            } else if !same {
                // a window with edits in it (details, delete, forward, bookmark, forms, pickers, files, notification settings, settings) is not thrown away by a click elsewhere
                if self.chan_modal() || self.files_modal() || self.notif_modal() || self.settings_modal() || self.security_modal() || self.admin_modal() || self.confirm_post.is_some() || self.picker.is_some() || self.pickers > 0 || self.post_dlg.is_some() || self.bm.modal() || self.emoji_mgr.is_some() {
                    self.status = "A notification was clicked: close this window first to open that channel.".into();
                } else {
                    self.go_to_channel(channel.clone());
                }
            }
            // the message is among the latest ones, which a window on the past does not show
            if same && !self.chat_hidden() && !(self.caps.crt && !root.is_empty()) {
                self.show_latest();
            }
            // collapsed reply threads: the reply is only in its thread (which shows beside such a window too: not `on_screen`)
            if self.caps.crt && !root.is_empty() && !self.chat_hidden() && self.current.as_deref() == Some(&channel) && self.thread.as_ref().is_none_or(|t| t.root != root) {
                self.open_thread(root);
                self.thread_jump = true;
            } else if self.caps.crt && !root.is_empty() && self.current.as_deref() != Some(&channel) {
                self.notif.then_thread = Some((channel, root)); // its team is on the way (`resume_link`)
            }
        }
    }

    /// Shown on the sign-in screen: the sign-out happened here, but not (for certain) on the server.
    pub(crate) fn on_logout_failed(&mut self, why: &str) {
        let note = format!("Signed out here, but the server did not confirm it ({}). That session may stay signed in: end it in Mattermost under Profile > Security > View and Log Out of Active Sessions.", clean_to(why, 120));
        // what sign-out itself had to say (unsent text left on the disk) stays
        self.status = if self.status.is_empty() { note } else { format!("{note} ({})", self.status) };
    }

    pub(crate) fn on_session_ended(&mut self) {
        let pat = self.token_login;
        let kept = pat && (self.keeps_session() || self.servers.saving()); // is there a saved token that we are keeping? (if saving it fails, that is added)
        self.sign_out_keeping(pat, Cmd::Abandon);
        let note = if kept {
            "The server rejected your personal access token. It is still saved; enter a new one to replace it."
        } else if pat {
            "The server rejected your personal access token. Enter a new one to sign in."
        } else {
            "The server ended your session. Please log in again."
        };
        self.status = if self.status.is_empty() { note.into() } else { format!("{note} ({})", self.status) };
    }

    /// Open a channel of the open team, or of another one by its link (which switches the team).
    fn go_to_channel(&mut self, channel: String) {
        if self.channels.iter().any(|c| c.id == channel) {
            self.open_channel(channel);
        } else if let Some(l) = self.away_link(&channel) {
            self.open_link(l);
        }
    }

    pub(crate) fn on_me(&mut self, m: Me) {
        self.asked.insert(m.id.clone());
        self.names.insert(m.id.clone(), m.username.clone());
        self.notif.prefs = notify::Prefs::of(&m);
        self.me = Some(m);
        self.claim_recent_searches(); // (also done in `Session`: whichever of the two arrives second finds both known)
    }

    pub(crate) fn on_teams(&mut self, t: Vec<Team>) {
        self.ws_fails = 0; // a new session starts connected; a stale count from before must not stick
        self.busy = false;
        self.logged_in = true;
        self.order_pending = 0;
        self.status.clear();
        self.teams = t;
        self.boot.teams(!self.teams.is_empty());
        self.load_flags();
        self.ask_away();
        self.load_favs();
        self.load_prefs();
        self.load_admin_access();
        self.cmd(Cmd::Recent);
        if self.custom.needs_load() {
            self.custom.started();
            self.cmd(Cmd::CustomEmoji);
        }
        if !self.teams.is_empty() {
            let first = pick_team(&self.last_team, &self.teams);
            self.select_team(first);
        }
    }

    pub(crate) fn on_err(&mut self, e: String) {
        self.busy = false;
        self.loading_older = None; // the request may have failed before reaching the server
        if let Some(w) = &mut self.window {
            w.asked = None;
        }
        self.status = e; // (cleaned and cut with every other status text at the start of `logic`)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_link_counts_only_for_the_waiting_attempt_and_once() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.logged_in = false;
        let ctx = egui::Context::default();
        extlink::offer(&app.ext_inbox, "mattermost://chat.example.com/login/desktop?x".into());
        app.open_external_links(&ctx);
        assert!(app.ext_focus.is_none(), "nothing is waiting: the window is not raised");
        let link = |state: &str| format!("mattermost://chat.example.com/login/desktop?client_token={state}&server_token=abc");
        app.on_sso_answer(&link("x"));
        assert!(!app.busy && app.sso.is_none());
        let a = sso::Attempt::new("https://chat.example.com", std::time::Instant::now()).unwrap();
        let page = a.page(&sso::Provider { label: String::new(), path: "/oauth/google/login" });
        let state = page.split_once('=').unwrap().1.to_string();
        app.sso = Some(sso::Step::Waiting(a));
        app.on_sso_answer(&link("x"));
        assert!(!app.busy && app.sso.is_some(), "a stranger's link must not end the attempt");
        app.on_sso_answer(&link(&state));
        assert!(app.busy && app.sso.is_none());
        assert!(!app.status.contains("abc"));
    }
}
