// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events of the session itself: sign-in and its answers, the keychain, a session that ended, a lost connection that came back, a clicked notification,
//! and a send that failed.

use super::*;

impl App {
    pub(crate) fn on_session(&mut self, server: String, token: String) {
        let mut problems = vec![];
        let old = Config::load().server;
        if !old.is_empty() && old != server {
            problems.extend(store::token_clear(&old).err()); // do not leave the previous server's token behind
        }
        problems.extend(self.config(&server).save().err());
        let r = if self.stay { store::token_set(&server, &token, self.token_login) } else { store::token_clear(&server) };
        problems.extend(r.err());
        if !problems.is_empty() {
            self.status = problems.join("; ");
        }
        self.server = server;
        self.claim_recent_searches();
        self.restore_drafts(); // before the first channel opens: it takes its draft from here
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
            self.status = store::token_clear(&url).err().unwrap_or_else(|| "Your session expired. Please log in again.".into());
        } else {
            // the saved sign-in is kept
            let what = if unreachable { "reach" } else { "sign in to" };
            self.status = format!("Could not {what} {}: {error}", boot_host(&url));
        }
    }

    pub(crate) fn on_send_failed(&mut self, channel: String, root: String, msg: String, files: Vec<Att>, error: String, send_id: u64) {
        if let Some((_, o, _)) = self.in_flight_opts.remove(&send_id) {
            if self.current.as_deref() == Some(&channel) && !self.send_opts.is_set() {
                self.send_opts = o;
            } else {
                if self.parked_opts.len() > 64 {
                    self.parked_opts.clear();
                }
                self.parked_opts.insert(channel.clone(), o); // comes back when that channel's box is shown
            }
        }
        // Files that were going with it come back too (a root-less send is a channel message; for another channel they wait with its draft).
        let mut skipped = 0;
        if !files.is_empty() {
            let list = if !root.is_empty() {
                match self.thread.as_mut() {
                    Some(th) if th.root == root => &mut th.attachments,
                    _ => self.thread_attach.entry(root.clone()).or_default(), // the thread was closed: they wait for it
                }
            } else if self.current.as_deref() == Some(&channel) {
                &mut self.attachments
            } else {
                self.attach_stash.entry(channel.clone()).or_default()
            };
            // they are on the server already (their ids are kept): sending again posts them without a new upload
            for f in files {
                if list.len() >= MAX_ATTACH || list.iter().any(|x| x.uid == f.uid || x.path == f.path) {
                    skipped += 1;
                    attach::forget(&f.path);
                } else {
                    list.push(f);
                }
            }
        }
        // Put the text back where it was written; if something new was typed there already, keep both.
        let draft = match self.thread.as_mut() {
            Some(th) if !root.is_empty() && th.root == root => Some(&mut th.draft),
            _ if !root.is_empty() => None, // the thread was closed meanwhile
            _ if self.current.as_deref() == Some(&channel) => Some(&mut self.draft),
            _ => Some(self.drafts.entry(channel).or_default()),
        };
        match draft {
            Some(d) => {
                *d = if d.is_empty() { msg } else { format!("{msg}\n{d}") };
                self.status = format!("Message not sent: {error}");
                if skipped > 0 {
                    self.status.push_str(&format!(" ({skipped} file(s) could not be put back.)"));
                }
            }
            None => self.status = format!("Reply not sent: {error}. Your text was: {msg}"),
        }
    }

    pub(crate) fn on_resync(&mut self) {
        self.threads_stale();
        self.cmd(Cmd::TeamsRefresh);
        self.team_unread_asked = -1000.0;
        self.cats_request();
        self.presence_asked = -1000.0; // events may have been missed: ask again now
        if let Some(t) = self.team_id().map(String::from) {
            self.cmd(Cmd::Channels(t));
        }
        if let Some(ch) = self.current.clone() {
            self.auto_read(&ch);
            self.cmd(Cmd::Posts(ch));
        }
        if let Some(th) = &self.thread {
            self.cmd(Cmd::Thread(th.root.clone(), th.cap));
        }
    }

    pub(crate) fn on_open_channel(&mut self, user: String, channel: String) {
        // A click on a notification of an earlier sign-in (another account) must do nothing.
        if click_applies(&user, self.my_id()) && self.channels.iter().any(|c| c.id == channel) {
            if self.current.as_deref() != Some(&channel) {
                // a window with edits in it (details, delete, picker, files, notification settings, settings) is not thrown away by a click elsewhere
                if self.chan_modal() || self.files_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal() || self.confirm_delete.is_some() || self.picker.is_some() {
                    self.status = "A notification was clicked: close this window first to open that channel.".into();
                } else {
                    self.open_channel(channel);
                }
            }
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    pub(crate) fn on_session_ended(&mut self) {
        let pat = self.token_login;
        let kept = pat && self.stay && store::storage() != store::Storage::Off; // is there a saved token that we are keeping?
        self.sign_out_keeping(pat);
        let note = if kept {
            "The server rejected your personal access token. It is still saved; enter a new one to replace it."
        } else if pat {
            "The server rejected your personal access token. Enter a new one to sign in."
        } else {
            "The server ended your session. Please log in again."
        };
        self.status = if self.status.is_empty() { note.into() } else { format!("{note} ({})", self.status) };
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
        self.status.clear();
        self.teams = t;
        self.boot.teams(!self.teams.is_empty());
        self.load_flags();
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
        self.status = e; // (cleaned and cut with every other status text at the start of `logic`)
    }
}
