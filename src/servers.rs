// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Several Mattermost servers, one on screen at a time (spec 077; `servers_live` keeps the others connected). The current server's settings are the top-level fields of `Config`
//! (as with one server); the others wait in `Config::others`. Switching builds a new `App`, so nothing of one server can reach the next.

use super::*;
use std::{collections::VecDeque, mem::{replace, take}, sync::{Mutex, PoisonError, atomic::{AtomicU8, Ordering}, mpsc}, time::Duration};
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
    failed.lock().unwrap_or_else(|e| e.into_inner()).push((boot_host(server), why.to_string()));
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
            let (hosts, whys): (Vec<_>, Vec<_>) = take(&mut *self.servers.failed.lock().unwrap_or_else(|e| e.into_inner())).into_iter().unzip();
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
                *clicked.lock().unwrap_or_else(PoisonError::into_inner) = Some((n.server, n.post));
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
        let Some((server, post)) = self.servers.clicked.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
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
mod tests {
    use super::*;

    fn draft(owner: &str, text: &str) -> store::Drafts {
        let mut d = store::Drafts::default();
        d.owner = owner.into();
        d.items = vec![store::Draft { key: "c:c1".into(), text: text.into(), at: store::unix_now(), channel: String::new(), plain: true }];
        d
    }

    fn two() -> Config {
        let b = Profile { server: "https://b.test".into(), name: "Bee".into(), username: "bob".into(), stay_signed_in: false, token_login: true, last_team: "tb".into(), drafts: draft("https://b.test\nu2", "for b"), ..Default::default() };
        Config { server: "https://a.test".into(), username: "ann".into(), last_team: "ta".into(), drafts: draft("https://a.test\nu1", "for a"), recent_searches: vec!["a secret".into()], others: vec![b], ..Default::default() }
    }

    #[test]
    fn what_is_not_to_be_kept_is_written_for_no_server() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.logged_in = true;
        app.server = "https://a.test".into();
        app.login.stay = true;
        app.drafts.store = draft("https://a.test\nu1", "words for a");
        (app.find.recent, app.find.owner) = (vec!["looked for a".into()], "a".into());
        app.servers.others = vec![Profile { recent_searches: vec!["looked for b".into()], recent_owner: "b".into(), ..two().others.remove(0) }];
        for (drafts, searches) in [(true, true), (true, false), (false, true)] {
            (app.settings.forget_drafts, app.settings.forget_searches) = (!drafts, !searches);
            let file = serde_json::to_string(&app.config("https://a.test")).unwrap();
            for text in ["words for a", "for b"] {
                assert_eq!(file.contains(&format!("\"{text}\"")), drafts, "{text}: {drafts} {searches}");
            }
            assert_eq!(file.matches("looked for").count(), if drafts && searches { 2 } else { 0 }, "{drafts} {searches}");
        }
    }

    #[test]
    fn switching_and_back_keeps_each_servers_own_things() {
        let mut c = two();
        assert!(!c.switch_to("https://nowhere.test"));
        assert_eq!(c, two());
        assert!(c.switch_to("https://b.test"));
        assert_eq!((c.server.as_str(), c.name.as_str(), c.username.as_str(), c.stay_signed_in, c.token_login), ("https://b.test", "Bee", "bob", false, true));
        assert_eq!(c.drafts.items[0].text, "for b");
        assert!(c.recent_searches.is_empty());
        assert_eq!(c.others.len(), 1);
        assert!(c.switch_to("https://a.test"));
        assert_eq!((c.username.as_str(), c.last_team.as_str(), c.drafts.items[0].text.as_str()), ("ann", "ta", "for a"));
        c.park();
        assert!(c.server.is_empty() && c.username.is_empty() && c.drafts.items.is_empty() && c.stay_signed_in && !c.token_login);
        assert_eq!(c.others.len(), 2);
        c.park(); // nothing current: no empty entry
        assert_eq!(c.others.len(), 2);
    }

    #[test]
    fn a_single_server_file_loads_as_it_was() {
        let c: Config = serde_json::from_str(r#"{"server":"https://x","username":"u","stay_signed_in":true,"last_team":"t9"}"#).unwrap();
        assert!(c.others.is_empty() && c.name.is_empty() && c.server == "https://x" && c.last_team == "t9" && c.stay_signed_in);
        // and a damaged list costs the list only
        let c: Config = serde_json::from_str(r#"{"server":"https://x","username":"u","stay_signed_in":true,"others":7}"#).unwrap();
        assert!(c.others.is_empty() && c.server == "https://x");
    }

    /// Signed in on A, in demo mode (no worker, no keychain, nothing written).
    fn on_a() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.drain();
        assert!(app.current.is_some() && !app.posts.is_empty() && !app.names.is_empty());
        (app.logged_in, app.login.stay, app.server, app.login.user) = (true, true, "https://a.test".into(), "ann".into());
        app.servers.others = two().others;
        app
    }

    #[test]
    fn a_link_for_another_server_waits_for_a_keychain_change() {
        let mut app = on_a();
        crate::permalink::tests::agreed(&mut app, "https://b.test/t/pl/abc");
        let (answer, rx) = mpsc::channel();
        app.servers.storing.push_back((false, rx));
        app.leave_for_link();
        assert!(app.server == "https://a.test" && app.jump.is_some() && !app.chan_modal(), "the link is kept, and nothing is in the way");
        answer.send(Ok(())).unwrap();
        app.servers_tick();
        app.leave_for_link();
        assert_eq!(app.login.url, "https://b.test");
        assert_eq!(app.ext.pending.take(true, std::time::Instant::now()).as_deref(), Some("mattermost://b.test/_/pl/abc"));

        let mut app = on_a();
        crate::permalink::tests::agreed(&mut app, "https://b.test/t/pl/abc");
        let (_answer, rx) = mpsc::channel();
        app.servers.storing.push_back((false, rx));
        app.now += 61.0;
        app.leave_for_link();
        assert!(app.jump.is_none() && app.server == "https://a.test" && app.status.contains("dropped"), "not for ever");
    }

    #[test]
    fn nothing_of_one_server_is_there_after_a_switch() {
        let mut app = on_a();
        app.draft = "typed on a".into();
        app.names.insert("u9".into(), "someone_on_a".into());
        app.ext.pending.push("mattermost://a.test/t/channels/c", std::time::Instant::now());
        let undo = egui::Id::NULL.with("box");
        app.ctx.data_mut(|d| d.insert_temp(undo, "typed on a".to_string()));
        let old_events = app.events.clone();
        let old_drafts_channel = app.current.clone().unwrap();
        app.on_server_unread("https://b.test".into(), (true, 3));
        app.on_picture(proto::Key::Emoji("e1".into()), Err("from a".into()));
        assert_eq!(embeds::why("emoji:e1").as_deref(), Some("from a"));
        app.switch_server(Act::Switch("https://b.test".into()));

        assert_eq!(app.login.url, "https://b.test");
        assert!(!app.logged_in && app.server.is_empty() && app.me.is_none());
        assert!(app.posts.is_empty() && app.channels.is_empty() && app.teams.is_empty() && app.names.is_empty() && app.current.is_none());
        assert!(app.draft.is_empty() && app.thread.is_none() && app.pics.files.is_empty() && app.pics.avatars.is_empty());
        assert_eq!(app.ctx.data_mut(|d| d.get_temp::<String>(undo)), None);
        assert_eq!(app.ext.pending.take(true, std::time::Instant::now()), None);
        assert_eq!(app.servers.total(), (false, 0));
        assert!(app.drafts.store.items.iter().all(|d| !d.text.contains("on a")));
        // a late answer (or a notification click) of the old worker goes to a channel nobody reads
        old_events.send(Evt::Err("from a".into()));
        old_events.send(Evt::OpenChannel { user: "me".into(), channel: old_drafts_channel.clone(), root: String::new() });
        assert!(app.rx.try_recv().is_err());
        // also once B is signed in: A says late that it has no image proxy, and that a picture failed (mtl-krqj)
        let attempt = app.gate.next();
        for e in [Evt::Attempt(attempt), Evt::Teams(vec![]), Evt::Caps(Default::default())] {
            app.events.send(e);
        }
        old_events.send(Evt::Caps(priority::Caps { no_image_proxy: true, ..Default::default() }));
        old_events.send(Evt::Picture(proto::Key::Emoji("late".into()), Err("from a".into())));
        app.drain();
        assert!(app.logged_in && !app.caps.no_image_proxy, "B has an image proxy: no direct loads");
        assert_eq!((embeds::why("emoji:e1"), embeds::why("emoji:late")), (None, None));
        // and A's unsent text is kept with A
        let a = &app.servers.others[0];
        assert_eq!(a.server, "https://a.test");
        assert!(a.drafts.items.iter().any(|d| d.text == "typed on a" && d.key == format!("c:{old_drafts_channel}")));
        assert!(a.drafts.owner.starts_with("https://a.test\n"));
        // signed in on B (signed out, the current server is read from the settings file, which demo mode does not have)
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://b.test".into());
        app.switch_server(Act::Switch("https://a.test".into()));
        assert!(app.drafts.store.items.iter().any(|d| d.text == "typed on a"));
        assert_eq!(app.servers.others[0].server, "https://b.test");
    }

    /// The fields of a state by name, as text: what is in it, or how much. One that can only be told by its type ends in "?".
    /// Every field has to be named, or it does not compile: a new one is in the test below at once.
    macro_rules! fields {
        ($($t:ident)::+ of $from:expr => $($f:ident),* $(,)?) => {{
            let $($t)::+ { $($f),* } = $from;
            vec![$((stringify!($f), (&Show($f)).text())),*]
        }};
    }
    struct Show<'a, T>(&'a T);
    impl<T: std::fmt::Debug> Show<'_, T> {
        fn text(&self) -> String { format!("{:?}", self.0) }
    }
    trait Amount { fn text(&self) -> String; }
    impl<T> Amount for Show<'_, Option<T>> {
        fn text(&self) -> String { format!("there: {}", self.0.is_some()) }
    }
    impl<T> Amount for Show<'_, Vec<T>> {
        fn text(&self) -> String { format!("{} in it", self.0.len()) }
    }
    impl<K, V> Amount for Show<'_, HashMap<K, V>> {
        fn text(&self) -> String { format!("{} in it", self.0.len()) }
    }
    impl<T> Amount for Show<'_, sidebar::Tracked<Vec<T>>> {
        fn text(&self) -> String { format!("{} in it", self.0.len()) }
    }
    impl<K, V> Amount for Show<'_, sidebar::Tracked<HashMap<K, V>>> {
        fn text(&self) -> String { format!("{} in it", self.0.len()) }
    }
    impl<K, V> Amount for Show<'_, std::cell::RefCell<HashMap<K, V>>> {
        fn text(&self) -> String { format!("{} in it", self.0.borrow().len()) }
    }
    impl Amount for Show<'_, drafts::DraftMap> {
        fn text(&self) -> String { format!("{:?}", **self.0) }
    }
    trait Opaque { fn text(&self) -> String; }
    impl<T> Opaque for &Show<'_, T> {
        fn text(&self) -> String { "?".into() }
    }

    fn app_fields(app: &App) -> Vec<(String, String)> {
        // (a group's own fields come as `group.field`, below)
        let mut all: Vec<(String, String)> = fields!(App of app =>
        tx, rx, login, logged_in, boot, gate, ext, quit_hold, me, teams, team, channels, current, posts, names, deactivated, lookups, draft,
        status, ok_status, switcher, unread_only, unread, token_login, ctx, demo, thread, list, panel, recall, alerts, settings, settings_open,
        admin, applied_theme, lang, last, find, last_notified, window_focused, badge, badge_focused, tray, md, prepared, links, drafts, dsync,
        missed, pics, media, edit, post_dlg, sched, history, picker, about, logo, chan, dm, details, details_seq, crt_owed, pins, bm, fl, threads,
        profile, security, fav, rows, sp, cats, row_cache, notif, unread_state, jump, visits, team_state, attach, attach_tx, attach_rx,
        who, cstat, recent, prefs_dirty, prefs_saved_at, mass, comp, custom, emoji_mgr, emoji_busy, cmdst, interact, boxes, reactions_in_flight,
        caps, send, burn, dels, offline, frame, ws_fails, announce, announce_flip, last_tick, last_tick_at, events, update, now, server, servers,
        ).into_iter().map(|(n, v)| (n.into(), v)).collect();
        let mut part = |group: &str, parts: Vec<(&str, String)>| {
            all.retain(|f| f.0 != group);
            all.extend(parts.into_iter().map(|(n, v)| (format!("{group}.{n}"), v)));
        };
        part("send", fields!(priority::SendState of &app.send => opts, kept, in_flight, echo_warn, unsent, next_id));
        part("burn", fields!(priority::BurnState of &app.burn => burns, opened, gone_files, burned, act_busy, members, asked, skew, secs, unburned, files));
        part("comp", fields!(autocomplete::State of &app.comp => open, dismissed, remote, sent, due, seq, click, rect));
        part("pics", fields!(pics::Pics of &app.pics => avatars, team_icons, files, retry, still_only, tiles, files_drawn, avatars_drawn, want_avatars, want_files, seen_files, video_len, video_ok, preview_ok));
        part("login", fields!(ui_login::Form of &app.login => url, user, pass, mfa, pat, stay, use_token, busy, sso));
        part("links", fields!(linkguard::Links of &app.links => known, known_key, known_at, known_gen, guard, ask, ok));
        part("recent", fields!(recent::State of &app.recent => list, top, loaded, dirty, saved_at));
        part("mass", fields!(massmention::State of &app.mass => open, focus, counts));
        part("last", fields!(store::Last of &app.last => team, channels, restore, dirty, saved_at, warned));
        part("team_state", fields!(teams::State of &app.team_state => browse, confirm, dlg, seq, admin, unread, unread_asked, unread_soon, unread_moved, read_there, muted, order, order_pending, open_after));
        part("attach", fields!(attach::State of &app.attach => open, stash, threads, pickers));
        part("edit", fields!(history::Edit of &app.edit => open, backup, stash, seen, confirm));
        part("media", fields!(viewers::State of &app.media => viewer, player, prefs, yt, web, inline, placed));
        part("chan", fields!(channels::State of &app.chan => dlg, confirm, owed, server, converting, fetched_at, unknown, refresh, refreshed_at));
        part("list", fields!(around::List of &app.list => more, loading_older, known, window, cap, heights, anchor, at_bottom, fresh, counted));
        part("offline", fields!(offline_ui::State of &app.offline => user, unverified, asked, channel, thread, dirty, saved_at, changes, names, confirmed, lost, left, flooded, owed, gone, away));
        part("dels", fields!(drain_posts::Deletes of &app.dels => ids, known, drops, healed));
        part("boxes", fields!(composer::Boxes of &app.boxes => preview, ids, last, refocus));
        part("who", fields!(drain_misc::Who of &app.who => presence, presence_asked, my_status_set, typing, typing_sent));
        part("panel", fields!(ui_thread::Panel of &app.panel => drafts, heights, jump, last, focus));
        part("lookups", fields!(drain_misc::Lookups of &app.lookups => asked, pending, blocked_until));
        part("find", fields!(search::State of &app.find => open, recent, owner));
        part("drafts", fields!(drafts::State of &app.drafts => others, store, fp, unfolded));
        part("ext", fields!(extlink::State of &app.ext => inbox, pending, focus));
        part("servers", fields!(State of &app.servers => name, others, unread, saved, removing, store, storing, ending, dlg, act, discard_asked, live, ended, level, told, clicked, failed));
        all
    }

    /// After a sign-out every field is as in an app that has just started with the same settings file, but for what `start_over` and
    /// `sign_out_keeping` carry over by name: that list is read from their source, so that a longer one has to be agreed to here.
    /// Many values can only be told by their type ("?"): only the reading of the source guards those. So what is carried over must be a plain
    /// assignment to `next.…` or `new.…` there; a `swap`, or a call that fills `next`, would not be seen.
    #[test]
    fn nothing_of_the_account_is_there_after_a_sign_out() {
        let assigned = |source: &str, of: &str| {
            let (_, body) = source.split_once(&format!("fn {of}(")).unwrap();
            let body = body.split_once("\n    }\n").unwrap().0;
            let body = body.split_once("self.start_over(cfg);").map_or(body, |b| b.1);
            let mut names: Vec<String> = vec![];
            for line in body.lines().filter(|l| l.contains(" = ")) {
                let to = line.split(" = ").next().unwrap();
                names.extend(to.split(['(', ',', ' ', ')']).filter_map(|w| ["next.", "new.", "self."].iter().find_map(|p| w.strip_prefix(p))).map(String::from));
            }
            names
        };
        assert_eq!(assigned(include_str!("servers.rs"), "start_over"), ["demo", "now", "window_focused", "gate", "quit_hold", "update", "media.prefs", "badge", "badge_focused", "tray", "tray.back", "clicked", "unread", "failed", "ending", "removing", "store", "storing"]);
        assert_eq!(assigned(include_str!("main.rs"), "sign_out_keeping"), ["login.url", "login.stay", "status"]);
        // the rest of what may differ: the clocks, and what is the same by its type only
        let carried = ["demo", "now", "window_focused", "gate", "quit_hold", "update", "media.prefs", "badge", "badge_focused", "tray", "login.url", "login.stay", "last_tick", "last_tick_at", "ctx", "servers.clicked", "servers.unread", "servers.failed", "servers.ending", "servers.removing", "servers.store", "servers.storing"];

        for on_purpose in [true, false] {
            let mut app = on_a();
            app.me = Some(demo::me());
            (*app.channels, app.teams) = (demo::channels(), demo::teams());
            let current = app.current.clone().unwrap();
            let t = || "LEAK".to_string();
            let post = app.posts[0].clone();
            let leaks = || HashMap::from([(t(), t())]);
            // what was typed, of each kind
            app.draft = "LEAK open box".into();
            app.drafts.others.insert("c-random".into(), "LEAK plain draft".into());
            app.drafts.others.insert("c-burn".into(), "LEAK burn-on-read".into());
            app.send.kept.insert("c-burn".into(), priority::SendOpts { channel: "c-burn".into(), burn: true, ..Default::default() });
            app.panel.drafts.insert(t(), t());
            app.thread = Some(Thread { root: t(), channel: current, posts: vec![post.clone()], draft: "LEAK reply".into(), attachments: vec![], error: String::new(), cap: 1, cut: false, newest_missing: false, filling: None });
            app.dsync.unshared.insert(draftsync::BoxKey::Thread(t()));
            *app.edit.open.borrow_mut() = Some((t(), t(), true));
            (app.edit.backup, app.edit.stash, app.edit.seen) = (leaks(), leaks(), HashMap::from([(t(), 1)]));
            (app.login.pass, app.login.mfa, app.login.pat) = (t(), t(), t());
            (app.find.recent, app.find.owner) = (vec![t()], t());
            // burn-on-read
            app.burn.unburned = Some((t(), t()));
            app.burn.files.borrow_mut().insert(t());
            app.burn.burned.insert(t());
            app.burn.opened.borrow_mut().insert(t(), post.clone());
            app.burn.gone_files.insert(t());
            app.burn.burns.insert(t(), priority::Deadline::after_ms(60_000));
            app.burn.members.insert(t(), 3);
            app.burn.asked.insert(t(), std::time::Instant::now());
            app.burn.act_busy.insert((t(), "ack"), std::time::Instant::now());
            (app.burn.skew, app.burn.secs) = (Some(5), 600);
            // caches and pictures
            app.names.insert(t(), t());
            let texture = app.ctx.load_texture("LEAK", egui::ColorImage::filled([1, 1], egui::Color32::RED), Default::default());
            for map in [&mut app.pics.avatars, &mut app.pics.files] {
                map.insert(t(), PicState::Ready(texture.clone()));
            }
            app.pics.team_icons.insert(t(), (1, PicState::Ready(texture)));
            app.list.counted.insert(t());
            app.last_notified.insert(t(), 1.0);
            app.team_state.unread.insert(t(), (1, 1));
            app.who.typing.insert(t(), vec![(t(), 1.0)]);
            (app.team_state.order, app.panel.last, app.links.ok) = (Some(t()), Some((t(), t())), Some(t()));
            (app.announce, app.ok_status, app.status) = ((t(), t()), t(), t());
            app.custom.set_list(Ok(vec![]));
            app.offline = offline_ui::State { unverified: true, asked: Some(1.0), channel: Some(offline_ui::Shown { at: 1, ids: HashSet::from([t()]) }), dirty: true, saved_at: Some(1.0), changes: HashMap::from([(t(), (t(), None))]), names: vec![t()], confirmed: 1, lost: HashSet::from([t()]), left: true, flooded: true, owed: vec![Box::new(|_| true)], gone: HashSet::from([t()]), ..Default::default() };
            app.servers.saved = true;
            (app.servers.dlg, app.servers.act, app.servers.discard_asked) = (Some(Dlg::Rename(t())), Some(Act::Add), Some(leaks()));
            app.servers.live.insert(t(), Default::default());
            app.servers.ended.insert(t(), "LEAK");
            app.servers.told.push((t(), t(), 1.0));
            app.servers.level.store(9, Ordering::Relaxed);
            app.servers.unread.insert(t(), (true, 1));
            // a picture pasted just now, its answer not read yet, and a file of mine
            let folder = crate::userdirs::cache().unwrap().join("matterless/paste");
            std::fs::create_dir_all(&folder).unwrap();
            let (pasted, mine) = (folder.join(format!("LEAK{on_purpose}.png")), crate::userdirs::cache().unwrap().join(format!("LEAK{on_purpose}.png")));
            for (file, ours) in [(&pasted, true), (&mine, false)] {
                std::fs::write(file, "x").unwrap();
                app.attach_tx.send(attach::Done { dest: Dest::Channel(t()), result: Ok(vec![file.clone()]), ours, picker: !ours }).unwrap();
            }
            app.ext.pending.push("mattermost://a.test/t/channels/leak", std::time::Instant::now());
            let undo = egui::Id::NULL.with("box");
            app.ctx.data_mut(|d| d.insert_temp(undo, t()));
            let (events, picked) = (app.events.clone(), app.attach_tx.clone());

            // (as the button does it: in the middle of a frame)
            app.ctx.clone().run_ui(Default::default(), |_| if on_purpose { app.sign_out() } else { app.sign_out_keeping(true, Cmd::Abandon) }).textures_delta.clear();

            assert!(!pasted.exists() && mine.exists());

            // late words of its threads
            app.logged_in = true;
            for e in [Evt::Notice(t()), Evt::PostedLive(post.clone(), "O".into()), Evt::Teams(demo::teams()), Evt::OpenChannel { user: t(), channel: t(), root: t() }] {
                events.send(e);
            }
            assert!(picked.send(attach::Done { dest: Dest::Channel(t()), result: Err(t()), ours: false, picker: false }).is_err());
            app.drain();
            app.logged_in = false;

            let kept = Config { stay_signed_in: false, ..app.config(&app.login.url) };
            let texts: Vec<&str> = kept.drafts.items.iter().map(|d| d.text.as_str()).collect();
            if on_purpose {
                assert!(texts.is_empty() && kept.recent_searches.is_empty() && kept.recent_owner.is_empty());
            } else {
                // a session that the server ended keeps on this computer what a restart would keep: never the burn-on-read text
                assert!(texts.contains(&"LEAK plain draft") && !texts.iter().any(|t| t.contains("burn-on-read") || *t == "LEAK reply"), "{texts:?}");
            }
            let mut fresh = App::with_config(egui::Context::default(), Default::default(), kept, false);
            fresh.drain(); // (it sets `servers.level`, and ran above)
            for ((name, now), (_, new)) in app_fields(&app).into_iter().zip(app_fields(&fresh)) {
                assert!(carried.contains(&name.as_str()) || now == new, "{name}: {now}, not {new}");
                assert!(!now.contains("LEAK") || (!on_purpose && ["find.recent", "find.owner"].contains(&name.as_str())), "{name}: {now}");
            }
            assert!(app.ext.pending.take(true, std::time::Instant::now()).is_none());
            assert_eq!(app.ctx.data_mut(|d| d.get_temp::<String>(undo)), None);
            assert_eq!(app.boot.phase(), boot::Phase::Login, "the form, not another sign-in with the saved token");
            demo::frame(&mut app, vec![]);
        }
    }

    #[test]
    fn an_update_goes_on_and_a_failed_sign_out_is_told_after_a_sign_out() {
        let mut app = on_a();
        let job = Arc::new(AtomicBool::new(false));
        app.update.install = update::Install::Busy(job.clone());
        let old = app.events.clone();
        app.sign_out();
        old.send(Evt::LogoutFailed("offline".into()));
        old.send(Evt::UpdateStaged(job, Err("no room".into())));
        for _ in 0..500 {
            app.drain();
            app.servers_tick();
            if !app.status.is_empty() && !matches!(app.update.install, update::Install::Busy(_)) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(app.status.contains("a.test: offline"), "{}", app.status);
        assert!(matches!(&app.update.install, update::Install::Failed(e) if e == "no room"));
    }

    /// Wait for the background thread of `remove_server`, then apply its answer.
    fn finish(app: &mut App) {
        for _ in 0..500 {
            app.servers_tick();
            if app.servers.removing.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no answer");
    }

    /// Wait until the store has answered everything.
    fn stored(app: &mut App) {
        app.finish_servers(Duration::from_secs(5));
        app.servers_tick();
        assert!(app.servers.storing.is_empty());
    }

    #[test]
    fn signing_in_does_not_wait_for_the_keychain_and_nothing_switches_meanwhile() {
        let mut app = on_a();
        app.next_gen();
        let (answer, asked) = mpsc::channel::<()>();
        app.on_session("https://a.test".into(), "token".into(), move |_, _, _| asked.recv().map_err(|e| e.to_string()));
        app.servers_tick();
        assert!(!app.servers.saved && !app.servers.storing.is_empty(), "the system is still asking for permission");
        app.switch_server(Act::Switch("https://b.test".into()));
        assert!(app.server == "https://a.test" && app.status.contains("still being changed"), "{}", app.status);
        answer.send(()).unwrap();
        stored(&mut app);
        assert!(app.servers.saved);
    }

    #[test]
    fn the_store_is_changed_in_the_order_asked_and_a_late_answer_is_not_the_next_sign_ins() {
        let mut app = on_a();
        app.next_gen();
        let (answer, asked) = mpsc::channel::<()>();
        let done = Arc::new(Mutex::new(vec![]));
        let step = |name: &'static str, r: Result<(), String>| {
            let done = done.clone();
            move || {
                done.lock().unwrap().push(name);
                r
            }
        };
        let save = step("save", Ok(()));
        app.change_store(true, move || {
            let _ = asked.recv();
            save()
        });
        app.change_store(false, step("delete", Err("denied".into())));
        app.next_gen();
        app.status = "Your session expired.".into();
        app.finish_servers(Duration::from_millis(50));
        assert!(done.lock().unwrap().is_empty(), "the wait before quitting has an end");
        answer.send(()).unwrap();
        stored(&mut app);
        assert_eq!((app.servers.saved, app.status.as_str()), (false, "Your session expired. (denied)"));
        app.change_store(true, step("save again", Ok(())));
        stored(&mut app);
        assert!(app.servers.saved);
        assert_eq!(*done.lock().unwrap(), ["save", "delete", "save again"]);
    }

    /// Run frames' worth of `servers_tick` until a background thread's failure is on the status line.
    fn wait_for_failure(app: &mut App) {
        for _ in 0..500 {
            app.servers_tick();
            if !app.status.is_empty() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_tray_menu_and_the_dock_still_reach_the_app_after_a_switch() {
        let mut app = on_a();
        let signals = app.tray.signals.clone();
        app.tray.back = Some(app.current.clone());
        app.switch_server(Act::Switch("https://b.test".into()));
        assert!(Arc::ptr_eq(&signals, &app.tray.signals) && app.tray.back.is_none());
    }

    #[test]
    fn a_failed_sign_out_is_told_after_the_switch_once_no_sign_in_is_running() {
        let mut app = on_a();
        app.login.stay = false;
        let (tx, rx) = mpsc::sync_channel(4);
        app.rx = rx; // the old worker's answers
        app.switch_server(Act::Switch("https://b.test".into()));
        app.login.busy = true;
        tx.send(Evt::Err("from a".into())).unwrap();
        tx.send(Evt::LogoutFailed("offline".into())).unwrap();
        while app.servers.failed.lock().unwrap().is_empty() {
            thread::sleep(Duration::from_millis(5));
        }
        app.servers_tick();
        assert!(app.status.is_empty(), "a sign-in would wipe it");
        app.login.busy = false;
        app.servers_tick();
        assert!(app.status.contains("a.test: offline") && !app.status.contains("from a"), "{}", app.status);
    }

    #[test]
    fn a_failed_delete_keeps_a_saved_server_and_a_failed_read_does_not() {
        let (no_read, no_delete) = (|_: &str| Err("no read".to_string()), |_: &str| Err("no delete".to_string()));
        let mut app = on_a();
        app.servers.others[0].stay_signed_in = true;
        app.remove_server("https://b.test", no_read, no_delete);
        finish(&mut app);
        assert!(app.servers.others.len() == 1 && app.status == "b.test was not removed: no delete", "{}", app.status);
        // the read alone fails: removed, and told that the session may live on
        app.status.clear();
        app.remove_server("https://b.test", no_read, |_| Ok(()));
        finish(&mut app);
        assert!(app.servers.others.is_empty() && app.status.contains("(b.test: no read)"), "{}", app.status);
        // nothing was saved for it: nothing can block or be left behind
        let mut app = on_a();
        app.remove_server("https://b.test", no_read, no_delete);
        finish(&mut app);
        assert!(app.servers.others.is_empty() && app.status.is_empty(), "{}", app.status);
    }

    #[test]
    fn removing_tells_a_sign_out_that_failed() {
        let mut app = on_a();
        app.servers.others[0].server = "http://127.0.0.1:1".into(); // nothing listens there
        app.remove_server("http://127.0.0.1:1", |_| Ok(Some(("token".into(), false))), |_| Ok(()));
        finish(&mut app);
        assert!(app.servers.others.is_empty());
        wait_for_failure(&mut app);
        assert!(app.status.contains("did not confirm it (127.0.0.1:1: "), "{}", app.status);
    }

    #[test]
    fn removing_does_not_wait_for_the_keychain_and_nothing_switches_meanwhile() {
        let mut app = on_a();
        app.servers.others[0].stay_signed_in = true;
        let (answer, asked) = mpsc::channel::<()>();
        app.remove_server("https://b.test", move |_| { let _ = asked.recv(); Ok(None) }, |_| if store::demo() { Ok(()) } else { Err("not in demo mode".into()) });
        app.servers_tick();
        assert!(app.servers.removing.is_some() && app.servers.others.len() == 1, "the system is still asking for permission");
        app.switch_server(Act::Switch("https://b.test".into()));
        assert!(app.server == "https://a.test" && app.status.contains("being removed"), "{}", app.status);
        // a second removal waits too
        app.remove_server("https://b.test", |_| panic!("asked twice"), |_| Ok(()));
        app.status.clear();
        answer.send(()).unwrap();
        finish(&mut app);
        assert!(app.servers.others.is_empty() && app.status.is_empty(), "{}", app.status);
    }

    #[test]
    fn a_removal_that_ends_after_a_sign_out_keeps_the_current_server() {
        let mut app = on_a();
        let (tx, rx) = mpsc::channel();
        app.servers.removing = Some(("https://b.test".into(), rx));
        app.sign_out_keeping(true, Cmd::Abandon);
        assert!(app.server.is_empty());
        tx.send((Ok(None), Ok(()))).unwrap();
        let cfg = app.finish_remove(two).unwrap();
        assert_eq!(cfg, Config { others: vec![], ..two() }, "its last team and drafts too");
    }

    /// A server that accepts everything: its address, and the first request it gets.
    fn a_server() -> (String, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let url = crate::testhttp::serve(usize::MAX, move |r| {
            let _ = tx.send(format!("{}\n{}", r.line, r.head.join("\n")).to_lowercase());
            crate::testhttp::answer(200, "{}")
        });
        (url, rx)
    }

    #[test]
    fn a_removal_ends_only_the_earlier_session_when_i_signed_in_again_meanwhile() {
        let (b, requests) = a_server();
        let mut app = on_a();
        app.servers.others[0].server = b.clone();
        let (answer, asked) = mpsc::channel::<()>();
        app.remove_server(&b, move |_| { let _ = asked.recv(); Ok(Some(("earlier".into(), false))) }, |_| Ok(()));
        // signed out of A and in to B by hand, which takes B out of the list
        app.servers.others.clear();
        app.next_gen();
        app.on_session(b.clone(), "newer".into(), |_, _, _| Ok(()));
        answer.send(()).unwrap();
        stored(&mut app);
        assert!(app.servers.saved && app.server == b && app.servers.removing.is_none());
        let sent: Vec<String> = requests.try_iter().collect();
        assert!(sent.len() == 1 && sent[0].contains("/users/logout") && sent[0].contains("bearer earlier"), "{sent:?}");
    }

    #[test]
    fn quitting_finishes_a_removal_and_waits_for_the_store() {
        let slow = || thread::sleep(Duration::from_millis(300));
        let (b, requests) = a_server();
        let mut app = on_a();
        app.servers.others[0].server = b.clone();
        app.servers.others[0].stay_signed_in = true;
        app.remove_server(&b, move |_| { slow(); Ok(Some(("token".into(), false))) }, |_| Ok(()));
        let (tx, deleted) = mpsc::channel();
        app.change_store(false, move || { slow(); tx.send(()).map_err(|e| e.to_string()) }); // a sign-out's delete
        eframe::App::on_exit(&mut app);
        assert!(app.servers.others.is_empty() && app.servers.removing.is_none());
        assert!(requests.try_recv().is_ok_and(|r| r.contains("/users/logout")), "the session is ended too");
        assert!(deleted.try_recv().is_ok());
    }

    #[test]
    fn a_delete_left_from_the_last_run_is_made_at_the_start_and_ended_by_a_new_sign_in() {
        let p = crate::userdirs::temp().join("forget-start-test").join("forget.json");
        store::FORGET.set(Some(p.clone()));
        let left = || { let _ = store::Forget::ask("https://a.test"); }; // the app quit with the question open
        // the start
        left();
        let mut app = on_a();
        stored(&mut app);
        assert!(!p.exists());
        // a sign-in saved over it; one that could not be saved leaves it
        for ok in [true, false] {
            left();
            app.on_session("https://a.test".into(), "token".into(), move |_, _, _| if ok { Ok(()) } else { Err("denied".into()) });
            stored(&mut app);
            assert_eq!(p.exists(), !ok);
        }
        // a sign-out that cannot be noted says so at once
        std::fs::write(&p, "{").unwrap();
        app.sign_out();
        assert!(app.status.contains("before you quit"), "{}", app.status);
        stored(&mut app);
        store::FORGET.set(None);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_sign_out_deletes_the_saved_sign_in_unless_it_is_kept() {
        for (keep, deletes) in [(false, 1), (true, 0)] {
            let mut app = on_a();
            app.sign_out_keeping(keep, Cmd::Logout);
            assert_eq!(app.servers.storing.len(), deletes);
            assert!(!app.servers.saving());
        }
    }

    #[test]
    fn a_rejected_access_token_is_called_saved_while_it_is_being_saved() {
        let mut app = on_a();
        app.next_gen();
        app.token_login = true;
        let (answer, asked) = mpsc::channel::<()>();
        app.on_session("https://a.test".into(), "token".into(), move |_, _, _| asked.recv().map_err(|e| e.to_string()));
        app.on_session_ended();
        assert!(app.status.contains("It is still saved"), "{}", app.status);
        answer.send(()).unwrap();
        stored(&mut app);
        assert!(app.servers.saved);
    }

    #[test]
    fn a_removal_that_never_answers_keeps_the_server() {
        let mut app = on_a();
        app.servers.others[0].stay_signed_in = true;
        app.servers.removing = Some(("https://b.test".into(), mpsc::channel().1)); // its thread is gone
        app.servers_tick();
        assert!(app.servers.others.len() == 1 && app.servers.removing.is_none() && app.status.contains("was not removed"));
    }

    #[test]
    fn every_server_that_failed_is_named_even_with_long_reasons() {
        let mut app = on_a();
        for server in ["https://one.test", "https://two.test", "https://three.test"] {
            note_failed(&app.servers.failed, &app.ctx, server, &"x".repeat(200));
        }
        app.servers_tick();
        assert!(app.status.contains("one.test, two.test, three.test: x"), "{}", app.status);
    }

    #[test]
    fn a_switch_ends_a_session_whose_token_could_not_be_saved() {
        let refuse = |_: &str, _: &str, _: bool| Err("keychain locked".to_string());
        // what the old worker is told; `restored`: the token came from the store
        let told = |restored: bool, set: fn(&str, &str, bool) -> Result<(), String>| {
            let mut app = on_a();
            if restored {
                app.boot = boot::Boot::new(true);
                app.on_stored(Ok(Some(("token".into(), false))));
                (app.login.busy, app.logged_in, app.boot) = (false, true, boot::Boot::new(false));
            } else {
                app.next_gen();
            }
            app.on_session("https://a.test".into(), "token".into(), set);
            stored(&mut app);
            let (tx, rx) = mpsc::channel();
            app.tx = tx;
            app.switch_server(Act::Switch("https://b.test".into()));
            assert_eq!(app.login.url, "https://b.test");
            assert!(!app.servers.saved, "nothing is known of the next sign-in yet");
            rx.try_iter().filter(|c| matches!(c, Cmd::Logout | Cmd::Abandon)).map(|c| matches!(c, Cmd::Logout)).collect::<Vec<_>>()
        };
        assert_eq!(told(false, refuse), [true], "it could never be used again: signed out");
        assert_eq!(told(false, |_, _, _| Ok(())), [false], "kept");
        assert_eq!(told(true, refuse), [false], "the token it was restored from is still saved");
    }

    #[test]
    fn a_session_the_server_ended_is_not_revoked() {
        let mut app = on_a();
        let (tx, rx) = mpsc::channel();
        app.tx = tx;
        app.on_session_ended();
        let sent: Vec<Cmd> = rx.try_iter().collect();
        assert!(!app.logged_in && sent.iter().any(|c| matches!(c, Cmd::Abandon)) && !sent.iter().any(|c| matches!(c, Cmd::Logout)));
    }

    #[test]
    fn a_switch_that_would_lose_something_is_refused() {
        let mut app = on_a();
        app.send.in_flight.insert(1, Default::default());
        app.switch_server(Act::Add);
        assert!(app.logged_in && app.server == "https://a.test" && app.status.contains("not sent"));
        app.send.in_flight.clear();
        *app.edit.open.borrow_mut() = Some(("p".into(), "half".into(), false));
        app.switch_server(Act::Add);
        assert!(app.logged_in);
        *app.edit.open.borrow_mut() = None;
        app.settings.forget_drafts = true;
        app.draft = "not kept anywhere".into();
        app.switch_server(Act::Add);
        assert!(app.logged_in && app.draft == "not kept anywhere");
        app.draft.clear();
        app.settings.forget_drafts = false;
        // a scheduled message on its way
        app.sched.busy = Some(("c".into(), String::new()));
        app.switch_server(Act::Add);
        assert!(app.logged_in && app.status.contains("scheduled"));
        app.sched.busy = None;
        // burn-on-read text is never saved, in the open channel or in another
        let here = app.current.clone().unwrap();
        for channel in [here.clone(), "other".to_string()] {
            app.send.opts = priority::SendOpts { channel: channel.clone(), burn: true, ..Default::default() };
            if channel == here {
                app.draft = "secret".into();
            } else {
                app.drafts.others.insert(channel.clone(), "secret".into());
            }
            app.switch_server(Act::Add);
            assert!(app.logged_in && app.status.contains("Burn-on-read"), "{channel}");
            app.draft.clear();
            app.drafts.others.remove(&channel);
        }
        app.send.opts = Default::default();
        // unsaved edits: asked about once, and again when they change
        app.edit.stash.insert("p1".into(), "half".into());
        app.switch_server(Act::Add);
        assert!(app.logged_in && app.status.contains("switch again"));
        app.edit.stash.insert("p2".into(), "more".into());
        app.switch_server(Act::Add);
        assert!(app.logged_in);
        app.switch_server(Act::Add);
        assert!(!app.logged_in && app.login.url.is_empty() && app.edit.stash.is_empty());
        assert_eq!(app.servers.others.len(), 2);
    }

    #[test]
    fn signing_in_elsewhere_keeps_the_old_entry_and_adopts_the_new_ones() {
        let mut app = on_a();
        let mut saved = two();
        saved.others.clear();
        app.settle_server(saved, "https://b.test");
        assert_eq!(app.servers.name, "Bee");
        assert_eq!(app.drafts.store.items[0].text, "for b");
        assert_eq!(app.last.team, "tb");
        assert_eq!(app.servers.others.iter().map(|p| p.server.as_str()).collect::<Vec<_>>(), ["https://a.test"]);
    }

    #[test]
    fn a_deleted_message_takes_its_unsaved_edit_with_it() {
        let mut app = on_a();
        app.edit.stash.insert("p1".into(), "half".into());
        app.drop_post("p1".into(), String::new());
        assert!(app.edit.stash.is_empty());
    }

    #[test]
    fn the_server_button_waits_for_the_session() {
        let mut app = on_a();
        let ctx = app.ctx.clone();
        for (server, ready) in [("", false), ("https://a.test", true)] {
            app.server = server.into();
            ctx.enable_accesskit();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1200.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            let tree = out.platform_output.accesskit_update.unwrap();
            let node = &tree.nodes.iter().find(|(_, n)| n.label() == Some("Servers")).unwrap().1;
            assert_eq!(node.is_disabled(), !ready);
        }
    }

    #[test]
    fn removing_forgets_only_that_server_and_unread_counts_only_listed_ones() {
        let mut app = on_a();
        app.on_server_unread("https://gone.test".into(), (true, 9));
        assert_eq!(app.servers.total(), (false, 0));
        app.on_server_unread("https://b.test".into(), (true, 2));
        assert_eq!(app.servers.total(), (true, 2));
        app.remove_server("https://b.test", |_| Ok(None), |_| Ok(()));
        finish(&mut app);
        assert!(app.servers.others.is_empty() && app.servers.total() == (false, 0) && app.logged_in);
    }

    fn note(channel: &str, asked: bool) -> servers_live::Note {
        servers_live::Note { server: "https://b.test".into(), channel: channel.into(), post: "p1".into(), title: "bob".into(), body: "hi".into(), asked }
    }

    #[test]
    fn another_servers_message_is_announced_with_its_name_once_in_a_while() {
        let mut app = on_a();
        app.alerts = true;
        app.settings.notify = settings::NotifyMode::Mentions;
        assert_eq!(app.server_note(&note("c1", false)), None);
        assert_eq!(app.server_note(&note("c1", true)), Some(("Bee: bob".into(), "hi".into())), "chatter before it does not use up its turn");
        assert_eq!(app.server_note(&note("c1", true)), None, "one per channel every 3 s");
        assert!(app.server_note(&note("c2", true)).is_some());
        app.now += TOLD_GAP;
        assert!(app.server_note(&note("c1", true)).is_some());
        // a server that invents channels gets its five, then waits
        let shown = (0..1000).filter(|i| app.server_note(&note(&format!("x{i}"), true)).is_some()).count();
        assert_eq!(shown, TOLD_MAX - 3);
        app.servers.others.push(Profile { server: "https://c.test".into(), ..Default::default() });
        assert!(app.server_note(&servers_live::Note { server: "https://c.test".into(), ..note("c1", true) }).is_some(), "another server has its own five");
        app.now += TOLD_SPAN;
        assert!(app.server_note(&note("c1", true)).is_some());
        assert_eq!(app.servers.told.len(), 1, "old ones are forgotten");
        app.now += TOLD_SPAN;
        app.alerts = false;
        assert_eq!(app.server_note(&note("c3", true)), None);
        app.alerts = true;
        app.servers.others.clear();
        assert_eq!(app.server_note(&note("c3", true)), None, "removed meanwhile");
    }

    #[test]
    fn a_server_that_signed_me_out_loses_its_count_and_says_why() {
        let mut app = on_a();
        app.on_server_unread("https://b.test".into(), (true, 3));
        app.on_server_ended("https://b.test".into(), servers_live::SIGNED_OUT);
        app.on_server_ended("https://gone.test".into(), servers_live::SIGNED_OUT);
        assert_eq!((app.servers.total(), app.servers.ended.len()), ((false, 0), 1));
        assert_eq!(app.servers.row("Bee", "https://b.test"), "Bee  (signed out)");
        app.on_server_unread("https://b.test".into(), (true, 0));
        assert_eq!(app.servers.row("Bee", "https://b.test"), "Bee  (unread)");
    }

    #[test]
    fn the_connections_hear_which_messages_the_app_wants() {
        let mut app = on_a();
        for (alerts, mode, level) in [(true, settings::NotifyMode::Mentions, 1), (false, settings::NotifyMode::All, 2), (true, settings::NotifyMode::All, 0)] {
            (app.alerts, app.settings.notify) = (alerts, mode);
            app.drain();
            assert_eq!(app.servers.level.load(Ordering::Relaxed), level);
        }
    }

    #[test]
    fn a_clicked_notification_switches_and_then_opens_the_message() {
        let click = |app: &mut App, server: &str| {
            *app.servers.clicked.lock().unwrap() = Some((server.into(), "p1".into()));
            let ctx = app.ctx.clone();
            app.server_click(&ctx);
        };
        let waiting = |app: &mut App| app.ext.pending.take(true, std::time::Instant::now()).and_then(|u| permalink::parse("https://b.test", &u));
        let mut app = on_a();
        // refused: something would be lost
        app.send.in_flight.insert(1, Default::default());
        click(&mut app, "https://b.test");
        assert!(app.server == "https://a.test" && app.status.contains("not sent") && waiting(&mut app).is_none());
        app.send.in_flight.clear();
        // a server that is not listed any more
        click(&mut app, "https://gone.test");
        assert!(app.server == "https://a.test" && waiting(&mut app).is_none());
        // the slot outlives the switch
        let slot = app.servers.clicked.clone();
        click(&mut app, "https://b.test");
        assert_eq!(app.login.url, "https://b.test");
        assert_eq!(waiting(&mut app), Some(permalink::Link::Post("p1".into())));
        *slot.lock().unwrap() = Some(("https://b.test".into(), "p2".into()));
        // while signing in the click waits, then opens without another switch
        let ctx = app.ctx.clone();
        app.login.busy = true;
        app.server_click(&ctx);
        assert!(waiting(&mut app).is_none());
        app.login.busy = false;
        app.server_click(&ctx);
        assert_eq!(waiting(&mut app), Some(permalink::Link::Post("p2".into())));
        assert_eq!(app.servers.others.len(), 1);
        // a summary has no message to open: only the switch
        *slot.lock().unwrap() = Some(("https://b.test".into(), String::new()));
        app.server_click(&ctx);
        assert!(slot.lock().unwrap().is_none() && waiting(&mut app).is_none());
    }

    #[test]
    fn a_click_waits_until_the_sign_in_is_saved() {
        let mut app = on_a();
        let (answer, asked) = mpsc::channel::<()>();
        app.change_store(true, move || asked.recv().map_err(|e| e.to_string()));
        *app.servers.clicked.lock().unwrap() = Some(("https://b.test".into(), "p1".into()));
        let ctx = app.ctx.clone();
        app.server_click(&ctx);
        assert!(app.server == "https://a.test" && app.status.is_empty() && app.servers.clicked.lock().unwrap().is_some(), "{}", app.status);
        answer.send(()).unwrap();
        stored(&mut app);
        app.server_click(&ctx);
        assert_eq!(app.login.url, "https://b.test");
    }

    #[test]
    fn the_app_badge_counts_the_other_servers_signed_in_or_not() {
        let mut app = on_a();
        let ctx = app.ctx.clone();
        app.unread.clear();
        app.caps.crt = false;
        app.unread.insert("c1".into(), (4, 2));
        app.on_server_unread("https://b.test".into(), (true, 3));
        app.update_badge(&ctx);
        assert_eq!(app.badge, "5");
        app.logged_in = false;
        app.update_badge(&ctx);
        assert_eq!(app.badge, "3");
        app.on_server_unread("https://b.test".into(), (true, 0));
        app.update_badge(&ctx);
        assert_eq!(app.badge, "•");
        app.on_server_unread("https://b.test".into(), (false, 0));
        app.update_badge(&ctx);
        assert_eq!(app.badge, "");
    }

    #[test]
    fn only_servers_with_a_kept_sign_in_get_a_connection() {
        let mut app = on_a(); // (b.test does not stay signed in)
        app.servers.live.insert("https://gone.test".into(), Default::default());
        app.servers.watch(&app.events);
        assert!(app.servers.live.is_empty());
    }

    #[test]
    fn the_rail_and_the_login_form_draw_the_list() {
        let mut app = on_a();
        app.on_server_unread("https://b.test".into(), (true, 2));
        app.servers.dlg = Some(Dlg::Remove("https://b.test".into()));
        let ctx = app.ctx.clone();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1200.0, 800.0))), ..Default::default() };
        ctx.run_ui(input.clone(), |ui| app.main_ui(ui)).textures_delta.clear();
        assert!(app.servers.modal() && app.any_modal());
        app.servers.dlg = None;
        app.logged_in = false;
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        assert!(app.servers.act.is_none());
    }
}
