// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Notification preferences (spec 044): my per-channel settings, my global ones, the "Notification preferences" dialog, and applying the
//! rules in `notify::decide` to a live post. This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use notify::{ChannelProps, Ignore, Incoming, Level, Prefs, Thread, Verdict};

/// The open dialog: the channel and the settings as edited so far.
struct Dialog {
    id: String,
    name: String,
    /// The settings when the dialog opened: only what differs is sent.
    orig: ChannelProps,
    draft: ChannelProps,
    /// The channel's settings are not known yet (asked from the server): nothing to edit or save until they arrive.
    loading: bool,
    error: Option<String>,
}

/// Everything about notification settings that lives for one session.
#[derive(Default)]
pub struct NotifState {
    /// My global settings, compiled when my user arrives (or changes).
    pub prefs: Prefs,
    /// My settings for the channels of the current team that differ from the defaults (rebuilt at every refresh).
    member: HashMap<String, ChannelProps>,
    /// Channels whose settings are known (every channel of the last member list, or one asked for), so "not in `member`" can tell defaults from unknown.
    known: HashSet<String>,
    dialog: Option<Dialog>,
}

fn level_name(l: Level) -> &'static str {
    match l {
        Level::Default => "Default",
        Level::All => "All new messages",
        Level::Mention => "Mentions only",
        Level::Nothing => "Nothing",
    }
}

/// My part in the thread of a reply (`root`, empty for a post that is not a reply), as far as the loaded posts show it.
fn thread_of(posts: &[Post], root: &str, me: &str) -> Thread {
    if root.is_empty() {
        Thread::None
    } else if posts.iter().any(|x| x.id == root && x.user_id == me) {
        Thread::Mine
    } else if posts.iter().any(|x| (x.root_id == root && x.user_id == me) || (x.id == root && x.participants.iter().any(|u| u == me))) {
        Thread::Joined
    } else {
        Thread::None
    }
}

impl App {
    /// My settings for a channel. The mute state is the sidebar's (`fav.muted`), the one source for `mark_unread`.
    fn props_of(&self, id: &str) -> ChannelProps {
        ChannelProps { mark_mentions_only: self.fav.muted.contains(id), ..self.notif.member.get(id).copied().unwrap_or_default() }
    }

    /// Take the settings from a fresh list of my memberships; a channel whose save is in flight keeps what I set.
    pub fn notif_apply_members(&mut self, ms: &[Member]) {
        let keep: HashMap<String, ChannelProps> = self.notif.member.iter().filter(|(id, _)| self.fav.is_busy(&format!("mute:{id}"))).map(|(k, v)| (k.clone(), *v)).collect();
        let fresh = ms.iter().filter(|m| !self.fav.is_busy(&format!("mute:{}", m.channel_id))).map(|m| (m.channel_id.clone(), ChannelProps::from_map(m.notify_props.as_ref())));
        self.notif.known = ms.iter().map(|m| m.channel_id.clone()).take(FLAGS_MAX).collect();
        self.notif.member = fresh.filter(|(_, p)| *p != ChannelProps { mark_mentions_only: p.mark_mentions_only, ..Default::default() }).take(FLAGS_MAX).chain(keep).collect();
    }

    /// What a live post does for me, by my channel and global settings.
    pub fn verdict(&self, p: &Post, direct: bool) -> Verdict {
        let me = self.my_id();
        let mut thread = thread_of(&self.posts, &p.root_id, me);
        // collapsed reply threads: the channel list holds no replies, so a thread I follow counts as one I took part in
        // shortcut: follow states are known for the newest listed and the opened threads; a post's `followers` would cover the rest
        if thread == Thread::None && self.caps.crt && self.threads.follow_label(&p.root_id) == Some(true) {
            thread = Thread::Joined;
        }
        let (incoming, props) = (Incoming { message: &p.message, mine: p.user_id == me, direct, thread }, self.props_of(&p.channel_id));
        notify::apply_mode(notify::decide(&incoming, &props, &self.notif.prefs), self.settings.notify, &incoming, &props)
    }

    /// The first member list after a reconnect: one notification that sums up what arrived meanwhile (never one per message).
    /// shortcut: the open team only (other teams show their rail badge); ask their member lists too if that is not enough.
    /// With collapsed reply threads these counts are root posts only: replies are summed up by `notify_missed_threads`.
    pub(crate) fn notify_missed(&mut self, ms: &[Member]) {
        let Some((since, before)) = self.missed.take() else { return };
        if !self.alerts || self.dnd_now() {
            return;
        }
        let mut found: Vec<(i64, String)> = ms
            .iter()
            .filter(|m| !(self.window_focused && self.current.as_deref() == Some(&m.channel_id)))
            .filter(|m| self.last_notified.get(&m.channel_id).is_none_or(|t| *t < since)) // told live already
            .filter_map(|m| {
                let total = self.channels.iter().find(|c| c.id == m.channel_id)?.total_msg_count;
                let (total_before, mentions_before) = before.get(&m.channel_id).copied().unwrap_or_default();
                let n = notify::missed((total, m.msg_count, m.mention_count), (total_before, mentions_before), &self.props_of(&m.channel_id), &self.notif.prefs, self.settings.notify);
                (n > 0).then(|| (n, m.channel_id.clone()))
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        let Some((_, first)) = found.first().cloned() else { return };
        let total = found.iter().fold(0i64, |a, f| a.saturating_add(f.0));
        let names = self.channel_names(found.iter().map(|f| f.1.as_str()));
        for (_, id) in found {
            self.last_notified.insert(id, self.now);
        }
        let body = format!("{total} new {} in {names}", if total == 1 { "message" } else { "messages" });
        self.show_missed(body, first, String::new());
    }

    /// The same for the threads I follow, from the first list after the reconnect (the open team only).
    /// shortcut: a second notification beside the channel one, and a reply that arrives live before that list is counted in both;
    /// only the first page of threads is compared.
    pub(crate) fn notify_missed_threads(&mut self, then: &crate::threads::Snapshot, rows: &[crate::threads::Row]) {
        if !self.alerts || self.dnd_now() {
            return;
        }
        let mut found: Vec<(i64, &crate::threads::Row)> = rows
            .iter()
            .filter(|r| !(self.window_focused && self.thread.as_ref().is_some_and(|t| t.root == r.id)))
            .filter(|r| self.channels.iter().any(|c| c.id == r.channel)) // an archived one can be neither named nor opened
            .filter_map(|r| {
                let (unread, mentions) = then.before(r)?;
                let n = notify::missed((r.unread, 0, r.mentions), (unread, mentions), &self.props_of(&r.channel), &self.notif.prefs, self.settings.notify);
                (n > 0).then_some((n, r))
            })
            .collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        let Some(&(_, first)) = found.first() else { return };
        let total = found.iter().fold(0i64, |a, f| a.saturating_add(f.0));
        let mut channels: Vec<&str> = Vec::new();
        for (_, r) in &found {
            if !channels.contains(&r.channel.as_str()) {
                channels.push(&r.channel);
            }
        }
        let body = format!("{total} new {} to threads you follow in {}", if total == 1 { "reply" } else { "replies" }, self.channel_names(channels.into_iter()));
        self.show_missed(body, first.channel.clone(), first.id.clone());
    }

    /// Up to three channel names, then how many more.
    fn channel_names<'a>(&self, ids: impl Iterator<Item = &'a str>) -> String {
        let ids: Vec<&str> = ids.collect();
        let mut names: Vec<String> = ids.iter().take(3).filter_map(|id| self.channels.iter().find(|c| c.id == *id)).map(|c| clean_name(&self.label(c))).collect();
        if ids.len() > 3 {
            names.push(format!("{} more", ids.len() - 3));
        }
        names.join(", ")
    }

    fn show_missed(&self, body: String, channel: String, root: String) {
        let (out, user) = (self.events.clone(), self.my_id().to_string());
        notify::show("While you were offline".into(), notify::preview(&body, 160), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel, root }));
    }

    pub fn settings_modal(&self) -> bool {
        self.settings_open.is_some()
    }

    pub fn notif_modal(&self) -> bool {
        self.notif.dialog.is_some()
    }

    /// Close the dialog (for `Some(id)`: only if it is about that channel).
    pub fn close_notif_dialog_for(&mut self, id: Option<&str>) {
        if self.notif.dialog.as_ref().is_some_and(|d| id.is_none_or(|i| d.id == i)) {
            self.notif.dialog = None;
        }
    }

    /// Open the dialog (not over another window). A channel whose settings are not known (another team's, or not in the last list) is asked for first.
    pub fn open_notif_dialog(&mut self, id: String) {
        if safe_id(&id).is_err() || self.other_windows() || self.notif_modal() {
            return;
        }
        let name = self.channels.iter().find(|c| c.id == id).map(|c| clean_name(&self.label(c))).unwrap_or_default();
        let loading = !self.notif.known.contains(&id);
        if loading {
            self.cmd(Cmd::NotifyLoad(id.clone()));
        }
        let orig = self.props_of(&id);
        self.notif.dialog = Some(Dialog { draft: orig, orig, id, name, loading, error: None });
    }

    /// The answer to `Cmd::NotifyLoad`: fills the dialog that waits for it.
    pub fn on_notify_loaded(&mut self, id: String, result: Result<ChannelProps, String>) {
        let Some(d) = self.notif.dialog.as_mut().filter(|d| d.id == id && d.loading) else { return };
        match result {
            Ok(p) => {
                d.loading = false;
                d.orig = p;
                d.draft = p;
                if !self.fav.is_busy(&format!("mute:{id}")) {
                    self.notif.member.insert(id.clone(), p);
                    self.notif.known.insert(id.clone());
                    self.set_muted_here(&id, p.mark_mentions_only);
                }
            }
            Err(e) => d.error = Some(format!("Could not load the settings: {}", clean_to(&e, 200))),
        }
    }

    /// Whether a save for this channel can start now (nothing else about it is in flight).
    fn can_save(&self, id: &str) -> bool {
        !self.fav.is_busy(&format!("mute:{id}"))
    }

    fn save_notif(&mut self, id: String, orig: ChannelProps, draft: ChannelProps) {
        let Some(body) = draft.diff(&orig) else { return };
        let prev = self.props_of(&id);
        self.fav.begin(format!("mute:{id}"));
        self.notif.member.insert(id.clone(), draft);
        self.set_muted_here(&id, draft.mark_mentions_only);
        self.cmd(Cmd::NotifyProps { id, body, prev });
    }

    pub fn on_notify_result(&mut self, id: String, prev: ChannelProps, error: Option<String>) {
        if !self.fav.end(&format!("mute:{id}")) {
            return; // not ours (a session that ended)
        }
        if let Some(e) = error {
            self.notif.member.insert(id.clone(), prev);
            self.set_muted_here(&id, prev.mark_mentions_only);
            self.status = format!("Could not save the notification settings: {}", clean_to(&e, 200));
        }
    }

    pub fn show_notif_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.notif.dialog.take() else { return };
        let busy = !self.can_save(&d.id);
        let global = level_name(self.notif.prefs.desktop());
        let mut decision = None;
        let ignore_now = |p: &ChannelProps| match p.ignore {
            Ignore::On => true,
            Ignore::Off => false,
            Ignore::Default => p.mark_mentions_only,
        };
        let out = crate::dialog::Dialog::new("notif_dialog", "Notification preferences").subtitle(&d.name).keep_on_backdrop().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if d.loading {
                    match &d.error {
                        Some(e) => crate::kit::banner(ui, crate::kit::Tone::Error, e),
                        None => drop(ui.label(crate::kit::muted("Loading…"))),
                    };
                    return;
                }
                if busy {
                    crate::kit::banner(ui, crate::kit::Tone::Info, "Another change to this channel is still being saved.");
                }
                crate::kit::section_header(ui, "Desktop notifications");
                for l in [Level::Default, Level::All, Level::Mention, Level::Nothing] {
                    let text = if l == Level::Default { format!("Default ({global})") } else { level_name(l).to_string() };
                    ui.radio_value(&mut d.draft.desktop, l, text);
                }
                crate::kit::section_header(ui, "Mark the channel unread for");
                crate::kit::segmented(ui, &mut d.draft.mark_mentions_only, &[(false, "All new messages"), (true, "Only mentions (muted)")]);
                let mut ignore = ignore_now(&d.draft);
                if crate::kit::switch_row(ui, "Ignore @channel, @here and @all", "", &mut ignore).changed() {
                    d.draft.ignore = if ignore { Ignore::On } else { Ignore::Off };
                }
            });
            dlg.footer(ui, |ui| {
                if !d.loading && crate::kit::primary(ui, "Save", !busy) {
                    decision = Some(true);
                }
                if crate::kit::secondary(ui, "Cancel", true) {
                    decision = Some(false);
                }
            });
        });
        if out.close {
            decision = Some(false);
        }
        match decision {
            Some(true) if !self.can_save(&d.id) => self.notif.dialog = Some(d), // keep the edits
            Some(true) => self.save_notif(d.id, d.orig, d.draft),
            Some(false) => {}
            // a click outside does not close it (unsaved edits would be lost); Esc, Cancel and the close button do
            None => self.notif.dialog = Some(d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(id: &str, root: &str, user: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "root_id": root, "user_id": user, "channel_id": "c", "message": "", "create_at": 1})).unwrap()
    }

    #[test]
    fn thread_detection_tells_my_threads_from_ones_i_joined() {
        let posts = [post("r1", "", "me"), post("a", "r1", "bob"), post("r2", "", "bob"), post("b", "r2", "me"), post("c", "r2", "bob"), post("r3", "", "bob"), post("d", "r3", "bob")];
        assert_eq!(thread_of(&posts, "", "me"), Thread::None);
        assert_eq!(thread_of(&posts, "r1", "me"), Thread::Mine);
        assert_eq!(thread_of(&posts, "r2", "me"), Thread::Joined);
        assert_eq!(thread_of(&posts, "r3", "me"), Thread::None);
        assert_eq!(thread_of(&posts, "unloaded", "me"), Thread::None);
    }

    #[test]
    fn a_save_in_flight_blocks_a_second_one_until_it_ends() {
        let mut f = FavState::default();
        assert!(!f.is_busy("mute:c"));
        f.begin("mute:c".into());
        assert!(f.is_busy("mute:c") && !f.is_busy("mute:d"));
        assert!(f.end("mute:c"));
        assert!(!f.end("mute:c")); // a late answer from an ended session finds nothing to end
    }
}
