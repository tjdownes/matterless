// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Several Mattermost servers, one on screen at a time (spec 077; `servers_live` keeps the others connected). The current server's settings are the top-level fields of `Config`
//! (as with one server); the others wait in `Config::others`. Switching builds a new `App`, so nothing of one server can reach the next.

use crate::sync::lock;
use super::*;
use std::{collections::VecDeque, mem::{replace, take}, sync::{Mutex, atomic::{AtomicU8, Ordering}, mpsc}, time::Duration};
use store::{Config, Profile};

/// Seconds between two notifications about one channel of another server.
const TOLD_GAP: f64 = 3.0;
/// And at most `TOLD_MAX` from one server in `TOLD_SPAN` seconds: it chooses the channel ids. The badge counts the rest.
const TOLD_MAX: usize = 5;
const TOLD_SPAN: f64 = 10.0;
const NAME_MAX: usize = 40;

/// What the list shows for a server: its name, else its address without the scheme.
fn label(name: &str, server: &str) -> String {
    if name.is_empty() { server.trim_start_matches("https://").to_string() } else { name.to_string() }
}

impl Config {
    fn take_active(&mut self) -> Profile {
        let p = Profile { server: take(&mut self.server), name: take(&mut self.name), username: take(&mut self.username), stay_signed_in: self.stay_signed_in, token_login: self.token_login, last_team: take(&mut self.last_team), last_channels: take(&mut self.last_channels), drafts: take(&mut self.drafts), recent_searches: take(&mut self.recent_searches), recent_owner: take(&mut self.recent_owner), offline_user: take(&mut self.offline_user) };
        (self.stay_signed_in, self.token_login) = (true, false);
        p
    }

    /// Move the current server (if there is one) among the others: the current fields are then empty, ready for a new one.
    pub fn park(&mut self) {
        let p = self.take_active();
        if !p.server.is_empty() {
            self.others.push(p);
        }
    }

    /// Make `server` (one of the others) current. False, and nothing changed, if it is not there.
    pub fn switch_to(&mut self, server: &str) -> bool {
        let Some(i) = self.others.iter().position(|p| p.server == server) else { return false };
        let p = self.others.remove(i);
        self.park();
        (self.server, self.name, self.username, self.stay_signed_in, self.token_login) = (p.server, p.name, p.username, p.stay_signed_in, p.token_login);
        (self.last_team, self.last_channels, self.drafts, self.recent_searches, self.recent_owner, self.offline_user) = (p.last_team, p.last_channels, p.drafts, p.recent_searches, p.recent_owner, p.offline_user);
        true
    }
}

pub enum Act {
    Switch(String),
    Add,
}

enum Dlg {
    Rename(String),
    Remove(String),
}

#[derive(Default)]
pub struct State {
    /// The current server's name ("" : shown by address).
    pub name: String,
    pub others: Vec<Profile>,
    /// (unread, mentions) of the others, by address.
    unread: HashMap<String, (bool, i64)>,
    /// The token of the current sign-in is in the store (read from there, or written there), so leaving this server can keep the session.
    pub saved: bool,
    /// The server being removed, and where the background thread's answer comes in.
    removing: Option<(String, mpsc::Receiver<Removed>)>,
    /// The newest thread that uses the store; each waits for the one before it.
    store: Option<thread::JoinHandle<()>>,
    /// The changes `change_store` asked for, oldest first: whether it saves the current sign-in, and where the answer comes in.
    storing: VecDeque<(bool, mpsc::Receiver<Result<(), String>>)>,
    /// The threads that end the sessions of removed servers.
    ending: Vec<thread::JoinHandle<()>>,
    dlg: Option<Dlg>,
    /// A switch asked for while drawing; done before the next frame (it replaces the whole `App`).
    pub act: Option<Act>,
    /// The unsaved edits I was warned about: asking to switch again with the same ones drops them.
    discard_asked: Option<HashMap<String, String>>,
    /// The live connections of the others, by address; dropping one ends it.
    live: HashMap<String, servers_live::Link>,
    /// Why a server's connection ended, by address.
    ended: HashMap<String, &'static str>,
    /// What the app wants to hear about (`servers_live::level`), shared with the connections.
    level: Arc<AtomicU8>,
    /// The last notifications: server, channel, when.
    told: Vec<(String, String, f64)>,
    /// The clicked notification's server and post. One slot; it outlives a switch, which replaces the whole `App`.
    clicked: Arc<Mutex<Option<(String, String)>>>,
    /// Sign-outs of servers left or removed that failed (host, why), until `servers_tick` can show them.
    failed: Failed,
}

/// What the store said: the saved token (and whether it is a personal access token), and the deletion.
type Removed = (Result<Option<(String, bool)>, String>, Result<(), String>);

type Failed = Arc<Mutex<Vec<(String, String)>>>;

fn note_failed(failed: &Failed, ctx: &egui::Context, server: &str, why: &str) {
    lock(failed).push((boot_host(server), why.to_string()));
    ctx.request_repaint();
}

impl State {
    pub fn new(name: String, others: Vec<Profile>) -> Self {
        Self { name, others, ..Default::default() }
    }

    /// Another sign-in begins: nothing is saved for it yet, whatever a late answer about an earlier one says.
    pub fn new_sign_in(&mut self) {
        self.saved = false;
        self.storing.iter_mut().for_each(|s| s.0 = false);
    }

    /// The current sign-in is being saved: the store has not answered yet.
    pub fn saving(&self) -> bool {
        self.storing.iter().any(|s| s.0)
    }

    /// A saved sign-in is being changed or a server removed: a switch is refused until that is done.
    pub fn settling(&self) -> bool {
        !self.storing.is_empty() || self.removing.is_some()
    }

    pub fn modal(&self) -> bool {
        self.dlg.is_some()
    }

    /// Connect to the other servers that have a saved sign-in, and end the connections to any others. Those that go on are not disturbed.
    pub fn watch(&mut self, out: &worker::Out) {
        let want: Vec<&String> = self.others.iter().filter(|p| p.stay_signed_in).map(|p| &p.server).collect();
        self.live.retain(|s, _| want.contains(&s));
        for s in want {
            self.live.entry(s.clone()).or_insert_with(|| {
                self.ended.remove(s);
                servers_live::connect(s, out, &self.level)
            });
        }
    }

    /// Tell the connections which messages the app would show; they send no others.
    pub fn set_level(&self, alerts: bool, mode: settings::NotifyMode) {
        self.level.store(servers_live::level(alerts, mode), Ordering::Relaxed);
    }

    /// Another server's line in the list.
    fn row(&self, name: &str, server: &str) -> String {
        match (self.unread.get(server), self.ended.get(server)) {
            (Some((_, n @ 1..)), _) => format!("{name}  ({n} mentions)"),
            (Some((true, _)), _) => format!("{name}  (unread)"),
            (_, Some(why)) => format!("{name}  ({why})"),
            _ => name.to_string(),
        }
    }

    /// All the other servers together: (something unread, mentions).
    pub fn total(&self) -> (bool, i64) {
        self.unread.values().fold((false, 0), |a, u| (a.0 || u.0, a.1.saturating_add(u.1)))
    }
}

impl App {
    /// Use the store on a thread, because the system may ask for permission first. One at a time, in the order asked: a sign-out's delete
    /// and the next sign-in's save must not swap.
    fn with_store(&mut self, job: impl FnOnce() + Send + 'static) {
        let (before, ctx) = (self.servers.store.take(), self.ctx.clone());
        #[cfg(any(test, feature = "demo"))]
        let demo = store::demo();
        self.servers.store = Some(thread::spawn(move || {
            if let Some(t) = before {
                let _ = t.join();
            }
            #[cfg(any(test, feature = "demo"))]
            if demo {
                store::set_demo(); // (it is per thread: without it the keychain would be used)
            }
            job();
            ctx.request_repaint();
        }));
    }

    /// Save or delete a saved sign-in; `store_answers` hears how it went. `saves`: it is the current sign-in that is saved.
    pub(crate) fn change_store(&mut self, saves: bool, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.servers.storing.push_back((saves, rx));
        self.with_store(move || {
            let _ = tx.send(job());
        });
    }

    /// Delete the saved sign-in of `server`; what is not confirmed before the app ends is made up for at the next start.
    pub(crate) fn forget_saved(&mut self, server: &str) {
        let (forget, noted) = store::Forget::ask(server); // (now: the thread may have to wait for an earlier question)
        if let Err(e) = noted {
            self.add_status(e);
        }
        self.change_store(false, move || forget.run(store::token_clear));
    }

    /// Say this too, after what the status line says already.
    pub(crate) fn add_status(&mut self, e: String) {
        self.status = if self.status.is_empty() { e } else { format!("{} ({e})", self.status) };
    }

    fn store_answers(&mut self) {
        while let Some((saves, rx)) = self.servers.storing.front() {
            let r = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                r => r.unwrap_or_else(|_| Err("the saved sign-in could not be changed".into())),
            };
            self.servers.saved |= *saves && r.is_ok(); // a restored token that cannot be written again is still there
            self.servers.storing.pop_front();
            if let Err(e) = r {
                self.add_status(e);
            }
        }
    }

    /// Before each frame: the switch asked for while drawing, and the answers of background threads: a removal, sign-outs that failed (not during a sign-in, which clears the status line).
    pub(crate) fn servers_tick(&mut self) {
        if let Some(act) = self.servers.act.take() {
            self.switch_server(act);
        }
        if !self.login.busy && !self.boot.splash() {
            self.removal_answer();
            self.store_answers();
            let (hosts, whys): (Vec<_>, Vec<_>) = take(&mut *lock(&self.servers.failed)).into_iter().unzip();
            if !hosts.is_empty() {
                self.on_logout_failed(&format!("{}: {}", hosts.join(", "), whys.join("; "))); // the end may be cut: the reasons, not the servers
            }
        }
    }

    /// Whether there was one.
    fn removal_answer(&mut self) -> bool {
        let Some(cfg) = self.finish_remove(Config::load) else { return false };
        if let Err(e) = cfg.save() {
            self.status = e;
        }
        true
    }

    /// Before the app ends: let the store finish, or a sign-out could leave the token behind, and finish a removal whose token is
    /// deleted: its session must end too, which gets 5 more seconds.
    /// shortcut: at most `max`; a system prompt open longer than that leaves the store as it was (a delete is tried again at the next start).
    pub(crate) fn finish_servers(&mut self, max: Duration) {
        let mut end = std::time::Instant::now() + max;
        loop {
            let stored = self.servers.store.as_ref().is_none_or(|t| t.is_finished()); // (looked at first: its answer is there then)
            if self.removal_answer() {
                end = end.max(std::time::Instant::now() + Duration::from_secs(5));
            }
            if stored && self.servers.ending.iter().all(|t| t.is_finished()) || std::time::Instant::now() >= end {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub(crate) fn on_server_unread(&mut self, server: String, u: (bool, i64)) {
        if self.servers.others.iter().any(|p| p.server == server) {
            self.servers.unread.insert(server, u);
        }
    }

    /// Signed out there, or the saved sign-in cannot be read: the list says so, and an old count would mislead.
    pub(crate) fn on_server_ended(&mut self, server: String, why: &'static str) {
        if self.servers.others.iter().any(|p| p.server == server) {
            self.servers.unread.remove(&server);
            if why == servers_live::SIGNED_OUT {
                self.wipe_copies(&server);
            }
            self.servers.ended.insert(server, why);
        }
    }

    /// Announce a message on another server, if the app's switches want it and its channel was not announced just now.
    pub(crate) fn on_server_post(&mut self, n: servers_live::Note) {
        if let Some((title, body)) = self.server_note(&n) {
            let (clicked, ctx) = (self.servers.clicked.clone(), self.ctx.clone());
            notify::show(title, body, self.settings.sound, move || {
                *lock(&clicked) = Some((n.server, n.post));
                ctx.request_repaint();
            });
        }
    }

    /// The title, which names the server, and the text; `None`: nothing is shown.
    fn server_note(&mut self, n: &servers_live::Note) -> Option<(String, String)> {
        let p = self.servers.others.iter().find(|p| p.server == n.server)?; // removed meanwhile
        let told = &mut self.servers.told;
        told.retain(|t| self.now - t.2 < TOLD_SPAN);
        let full = told.iter().filter(|t| t.0 == n.server).count() >= TOLD_MAX;
        let just_now = told.iter().any(|t| t.0 == n.server && t.1 == n.channel && self.now - t.2 < TOLD_GAP);
        if !servers_live::wanted(n.asked, self.settings.notify, self.alerts) || full || just_now {
            return None;
        }
        told.push((n.server.clone(), n.channel.clone(), self.now));
        Some((format!("{}: {}", label(&p.name, &p.server), n.title), n.body.clone()))
    }

    /// A clicked notification of another server: switch there (unless I am there by now), then open the message like a link from outside,
    /// which waits for the sign-in and the channel list. A refused switch says why on the status line.
    pub(crate) fn server_click(&mut self, ctx: &egui::Context) {
        if self.login.busy || (self.logged_in && self.server.is_empty()) || !self.servers.storing.is_empty() {
            return; // a sign-in is on its way, or is still being saved: the click waits for it
        }
        let Some((server, post)) = lock(&self.servers.clicked).take() else { return };
        self.show_window(ctx);
        if self.current_server() != server {
            self.switch_server(Act::Switch(server.clone()));
        }
        if self.current_server() == server && !post.is_empty() {
            let place = server.split_once("://").map_or(server.as_str(), |s| s.1);
            self.ext.pending.push(&format!("mattermost://{place}/_/pl/{post}"), std::time::Instant::now()); // (the team part is not looked at)
        }
        ctx.request_repaint();
    }

    /// The address of the server on screen: the session's, else the one on the sign-in form.
    fn current_server(&self) -> &str {
        if self.server.is_empty() { &self.login.url } else { &self.server }
    }

    /// A session began on `server`; `saved` is the settings file as it was. A different current server is kept in the list when there
    /// are others (with only one, the new address replaces it); an entry for `server` hands over its name, drafts and searches.
    pub(crate) fn settle_server(&mut self, mut saved: Config, server: &str) {
        if !saved.server.is_empty() && saved.server != server {
            if self.servers.others.is_empty() {
                let old = take(&mut saved.server);
                self.forget_saved(&old); // do not leave the previous server's token behind
                self.wipe_copies(&old);
            } else {
                self.servers.others.push(saved.take_active());
                self.drafts.store = Default::default();
            }
            self.servers.name.clear();
        }
        if let Some(i) = self.servers.others.iter().position(|p| p.server == server) {
            let p = self.servers.others.remove(i);
            self.servers.unread.remove(server);
            (self.servers.name, self.drafts.store, self.find.recent, self.find.owner) = (p.name, p.drafts, p.recent_searches, p.recent_owner);
            (self.last.team, self.last.channels) = (p.last_team, p.last_channels);
            // the team list came first and opened another team (the channel list has not arrived yet)
            if !self.teams.is_empty() && self.current.is_none() {
                let i = pick_team(&self.last.team, &self.teams);
                if i != self.team {
                    self.select_team(i);
                }
            }
        }
    }

    /// Whether the current sign-in can be used again later: "Stay signed in" is on (it never is without a store) and the token was saved.
    pub(crate) fn keeps_session(&self) -> bool {
        self.login.stay && self.servers.saved
    }

    /// Why a switch would lose something, if it would.
    pub(crate) fn switch_blocker(&self) -> Option<String> {
        let typed = || [self.draft.as_str(), self.thread.as_ref().map_or("", |t| t.draft.as_str())].into_iter().chain(self.drafts.others.values().map(String::as_str)).chain(self.panel.drafts.values().map(String::as_str)).chain(self.dsync.kept.values().map(|k| k.draft.text.as_str())).any(|t| !t.trim().is_empty());
        let why = if self.servers.removing.is_some() {
            Some("A server is being removed: answer the keychain prompt first, or restart the app.") // also keeps its token from being used, or saved again, meanwhile
        } else if !self.servers.storing.is_empty() {
            Some("Your saved sign-in is still being changed: answer the keychain prompt first, or restart the app.") // whether the session can be kept is not known yet
        } else if self.quit_would_drop() {
            Some("Save or discard what you typed in the Admin console first.")
        } else if self.attach.pickers > 0 || self.all_atts().any(|a| !self.kept_on_server(a)) {
            Some("Send or remove the attached files first.")
        } else if self.fl.saving() {
            Some("A file is still being saved: wait for it, or cancel it, first.")
        } else if self.sched.pending() {
            Some("A scheduled message is still being saved or was refused: finish it (open its team) first.")
        } else if let Some(key) = self.waiting_burn_text() {
            return Some(format!("Burn-on-read text is never saved, and some waits in {}. Open it and send or clear the text, or choose Restore or Dismiss above the box. Signing out drops it.", self.box_name(&key)));
        } else if !self.send.unsent.is_empty() || !self.send.in_flight.is_empty() {
            Some("A message is not sent yet: wait for it, or delete it.")
        } else if self.edit.open.borrow().is_some() {
            Some("Save or cancel the message you are editing first.")
        } else if matches!(self.update.install, update::Install::Busy(_)) {
            Some("An update is downloading: wait for it first.")
        } else if self.logged_in && !self.keeps_drafts() && typed() {
            Some("Drafts are not kept on this computer: send or clear your unsent text first.")
        } else {
            None
        };
        why.map(String::from)
    }

    /// The settings to write now. Signed out, the current server is only known from the file (`load` reads it).
    pub(crate) fn config_now(&self, load: impl FnOnce() -> Config) -> Config {
        if self.logged_in && !self.server.is_empty() {
            self.config(&self.server)
        } else {
            Config { name: self.servers.name.clone(), others: self.others_to_save(), ..load() }
        }
    }

    /// The servers I am not on, as they may be written: what the settings say not to keep is kept for none of them.
    pub(crate) fn others_to_save(&self) -> Vec<Profile> {
        let mut others = self.servers.others.clone();
        for p in &mut others {
            if self.settings.forget_drafts {
                p.drafts = p.drafts.without_text();
            }
            if self.settings.forget_drafts || self.settings.forget_searches {
                (p.recent_searches, p.recent_owner) = Default::default();
            }
        }
        others
    }

    /// Leave the current server for another (`Act::Switch`) or for an empty sign-in form (`Act::Add`).
    pub(crate) fn switch_server(&mut self, act: Act) {
        if let Some(why) = self.switch_blocker() {
            self.status = why;
            return;
        }
        if !self.edit.stash.is_empty() && self.servers.discard_asked.as_ref() != Some(&self.edit.stash) {
            self.servers.discard_asked = Some(self.edit.stash.clone());
            self.status = "You have unsaved edits: edit those messages again to save them, or switch again to discard them.".into();
            return;
        }
        // everything of this server is saved first
        self.finish_copies();
        self.flush_prefs(true);
        self.sync_drafts();
        self.flush_remembered(true);
        if self.recent.dirty && self.recent.loaded {
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent.list)));
        }
        let mut cfg = self.config_now(Config::load);
        match act {
            Act::Switch(to) => {
                if !cfg.switch_to(&to) {
                    return;
                }
            }
            Act::Add => cfg.park(),
        }
        if let Err(e) = cfg.save() {
            self.status = e;
            return;
        }
        // a sign-in that is not kept could never be used again: end it on the server
        let keep = self.keeps_session();
        self.cmd(if keep { Cmd::Abandon } else { Cmd::Logout });
        // (until the thread of `finish_copies` is done, a file may still have them; not `flooded`, which the next list ends)
        let (gone, lost) = (take(&mut self.offline.gone), take(&mut self.offline.lost));
        self.start_over(cfg);
        (self.offline.gone, self.offline.lost) = (gone, lost);
        self.ctx.request_repaint();
    }

    /// A fresh app takes the place of this one, for the server `cfg` names: after a sign-out and at a switch of servers. Only what is
    /// carried over by name below survives, so nothing of the session does, a field added later included; and its channels go with it, so
    /// no thread of it reaches the new one. The caller has saved what is to be kept, and told the worker how the session ends.
    pub(crate) fn start_over(&mut self, cfg: Config) {
        let ended = self.current_server().to_string();
        // what does not end or go by being dropped
        self.clean_open_dir();
        self.fl.reset(); // cancels what is being saved
        self.close_youtube();
        latex::forget(&self.ctx); // (its helper process and thread would outlive the memory cleared here)
        // text box undo history, cached previews. shortcut: also forgets the folds egui keeps; keep those if it annoys
        self.ctx.data_mut(|d| d.clear());
        self.ctx.forget_all_images();
        spell::forget();
        embeds::forget_failures();
        social::forget();
        let mut next = App::with_config(self.ctx.clone(), self.ext.inbox.clone(), cfg, self.demo.is_none());
        next.demo = self.demo.take();
        // device-wide things carry over, nothing of a server does
        (next.now, next.window_focused) = (self.now, self.window_focused);
        next.gate = take(&mut self.gate);
        next.next_gen(); // an attempt of the old worker that is still running stops
        next.quit_hold = self.quit_hold.clone();
        next.update = take(&mut self.update);
        next.media.prefs = take(&mut self.media.prefs);
        (next.badge, next.badge_focused) = (take(&mut self.badge), self.badge_focused);
        next.tray = take(&mut self.tray); // the menu, the Dock and the quit hook hold its signals
        next.tray.back = None; // a channel of the old server
        let (old, new) = (&mut self.servers, &mut next.servers);
        new.clicked = old.clicked.clone();
        new.unread = take(&mut old.unread); // the badge keeps its count while the connections come back
        new.unread.retain(|s, _| new.others.iter().any(|p| p.server == *s));
        new.failed = take(&mut old.failed);
        new.ending = take(&mut old.ending);
        // (a sign-out can come while the store is asked; a switch waits for it)
        (new.removing, new.store, new.storing) = (old.removing.take(), old.store.take(), take(&mut old.storing));
        let old = replace(self, next);
        // a pasted picture that nobody has put in a box yet (one that comes later finds nobody, and `attach::paste` deletes it)
        old.attach_rx.try_iter().filter(|d| d.ours).flat_map(|d| d.result.unwrap_or_default()).for_each(|p| attach::forget(&p));
        // of the old channel only this is heard: that the sign-out failed, and the updater, which belongs to no session
        let (rx, failed, out, ctx) = (old.rx, self.servers.failed.clone(), self.events.clone(), self.ctx.clone());
        thread::spawn(move || {
            for e in rx {
                match e {
                    Evt::LogoutFailed(why) => note_failed(&failed, &ctx, &ended, &why),
                    Evt::Update { .. } | Evt::UpdateStaged(..) => out.send(e),
                    _ => {}
                }
            }
        });
    }

    /// Forget another server. Its saved sign-in is read and deleted on a thread, because the system may ask for permission first;
    /// `finish_remove` does the rest. `get` and `clear` are `store::token_get` and `store::token_clear`.
    fn remove_server(&mut self, server: &str, get: impl FnOnce(&str) -> Result<Option<(String, bool)>, String> + Send + 'static, clear: impl FnOnce(&str) -> Result<(), String> + Send + 'static) {
        if self.servers.removing.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.servers.removing = Some((server.to_string(), rx));
        let server = server.to_string();
        self.with_store(move || {
            let session = get(&server); // read before it is deleted; a failed read does not stop the delete
            let _ = tx.send((session, clear(&server)));
        });
    }

    /// The store answered: drop the entry and drafts, and end the session (in the background). If a saved sign-in could not be deleted
    /// the entry stays, so removing can be tried again. Returns the settings to write, if they changed.
    fn finish_remove(&mut self, load: impl FnOnce() -> Config) -> Option<Config> {
        let (server, rx) = self.servers.removing.as_ref()?;
        let (session, cleared) = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            r => r.unwrap_or_else(|_| (Ok(None), Err("the saved sign-in could not be deleted".into()))),
        };
        let server = &server.clone();
        self.servers.removing = None;
        // signed in to it by hand meanwhile: it left the list, and the token is the earlier session's (the new one is saved after the delete)
        let again = self.server == *server;
        let saved = self.servers.others.iter().any(|p| p.server == *server && p.stay_signed_in);
        if let Err(e) = cleared && saved {
            self.status = format!("{} was not removed: {e}", boot_host(server));
            return None;
        }
        if let Err(e) = &session && (saved || again) {
            note_failed(&self.servers.failed, &self.ctx, server, e);
        }
        self.servers.others.retain(|p| p.server != *server);
        self.servers.unread.remove(server);
        self.wipe_copies(server);
        // a personal access token belongs to the account and is never revoked
        if let Ok(Some((token, false))) = session {
            let (server, failed, ctx) = (server.to_string(), self.servers.failed.clone(), self.ctx.clone());
            self.servers.ending.retain(|t| !t.is_finished());
            self.servers.ending.push(thread::spawn(move || {
                let r = api::Client::from_token(&server, &token).and_then(|c| c.logout());
                if let Err(e) = r && !api::is_unauthorized(e.as_ref()) { // 401: already ended
                    note_failed(&failed, &ctx, &server, &e.to_string());
                }
            }));
        }
        if self.demo.is_none() {
            self.servers.watch(&self.events);
        }
        Some(self.config_now(load))
    }

    /// The button under the teams: the other servers, adding, renaming, removing.
    pub(crate) fn server_button(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        // between the team list and the session the current address is not known yet: a switch then could not keep this server
        let ready = !self.server.is_empty();
        let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), if ready { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
        icons::paint(p, rect.shrink(11.0), icons::Icon::Globe, if ready { pal().muted } else { pal().faint });
        let (unread, mentions) = self.servers.total();
        let at = rect.right_top() + vec2(-4.0, 4.0);
        if mentions > 0 {
            p.circle_filled(at, 8.0, pal().badge_bg);
            p.text(at, Align2::CENTER_CENTER, teams::badge_text(mentions), FontId::proportional(if mentions > 9 { 8.5 } else { 10.0 }), pal().on_badge);
        } else if unread {
            p.circle_filled(at, 5.0, pal().text);
        }
        let tip = match (unread, mentions) {
            (_, 1..) => format!("Servers: {mentions} mentions elsewhere"),
            (true, _) => "Servers: unread messages elsewhere".into(),
            _ => "Servers".into(),
        };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, &tip));
        kit::focus_ring(ui, &resp);
        let resp = resp.on_hover_text(&tip);
        egui::Popup::menu(&resp).id(egui::Id::NULL.with("rail_servers")).show(|ui| self.server_menu(ui));
        if self.servers.act.is_some() {
            ui.ctx().request_repaint(); // the switch happens before the next frame
        }
    }

    fn server_menu(&mut self, ui: &mut egui::Ui) {
        let current = label(&self.servers.name, &self.server);
        let mut all: Vec<(String, Option<String>)> = self.servers.others.iter().map(|p| (label(&p.name, &p.server), Some(p.server.clone()))).collect();
        all.push((current.clone(), None));
        all.sort();
        for (name, server) in &all {
            let Some(server) = server else {
                let _ = ui.selectable_label(true, name);
                continue;
            };
            if ui.button(self.servers.row(name, server)).clicked() {
                self.servers.act = Some(Act::Switch(server.clone()));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Add server…").clicked() {
            self.servers.act = Some(Act::Add);
            ui.close();
        }
        if ui.button("Rename this server…").clicked() {
            self.servers.dlg = Some(Dlg::Rename(current));
            ui.close();
        }
        for (name, server) in all {
            if let Some(server) = server
                && ui.add_enabled(self.servers.removing.is_none(), egui::Button::new(if self.servers.removing.as_ref().is_some_and(|r| r.0 == server) { format!("Removing {name}…") } else { format!("Remove {name}…") })).clicked()
            {
                self.servers.dlg = Some(Dlg::Remove(server));
                ui.close();
            }
        }
    }

    pub(crate) fn server_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.servers.dlg.take() else { return };
        let (mut done, mut ok) = (false, false);
        let r = motion::modal(ctx, egui::Id::NULL.with("server_dlg")).show(ctx, |ui| {
            ui.set_width(340.0);
            crate::a11y::window(ui, if matches!(dlg, Dlg::Rename(_)) { "Rename this server" } else { "Remove a server" });
            let action = match &mut dlg {
                Dlg::Rename(name) => {
                    ui.label(RichText::new("Name of this server").strong());
                    let r = ui.add(egui::TextEdit::singleline(name).char_limit(NAME_MAX).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Name of this server"));
                    ok = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if !ok && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    "Save"
                }
                Dlg::Remove(server) => {
                    let name = self.servers.others.iter().find(|p| p.server == *server).map_or_else(String::new, |p| label(&p.name, &p.server));
                    ui.label(RichText::new(format!("Remove {name}?")).strong());
                    ui.label(format!("You are signed out of {server} on this computer and its unsent drafts are deleted."));
                    "Remove"
                }
            };
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                done = kit::secondary(ui, "Cancel", true);
                ok |= if action == "Remove" { kit::danger(ui, action, true) } else { kit::primary(ui, action, true) };
            });
        });
        if ok {
            match dlg {
                Dlg::Rename(name) => {
                    self.servers.name = clean_to(name.trim(), NAME_MAX);
                    self.save_settings();
                }
                Dlg::Remove(server) => self.remove_server(&server, store::token_get, store::token_clear),
            }
        } else if !done && !r.should_close() {
            self.servers.dlg = Some(dlg);
        }
    }

    /// The login form's way to the other servers.
    pub(crate) fn server_links(&mut self, ui: &mut egui::Ui) {
        if self.login.busy || self.servers.others.is_empty() {
            return;
        }
        ui.label(RichText::new("Your other servers").color(pal().muted));
        for p in &self.servers.others {
            if ui.link(format!("Switch to {}", label(&p.name, &p.server))).clicked() {
                self.servers.act = Some(Act::Switch(p.server.clone()));
                ui.ctx().request_repaint();
            }
        }
        ui.add_space(8.0);
    }
}

#[cfg(test)]
mod tests;
