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
    } else if posts.iter().any(|x| x.root_id == root && x.user_id == me) {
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
        let thread = thread_of(&self.posts, &p.root_id, me);
        let (incoming, props) = (Incoming { message: &p.message, mine: p.user_id == me, direct, thread }, self.props_of(&p.channel_id));
        notify::apply_mode(notify::decide(&incoming, &props, &self.notif.prefs), self.settings.notify, &incoming, &props)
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
        crate::motion::modal(ui.ctx(), ui.make_persistent_id("notif_dialog"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui.label(RichText::new("Notification preferences").strong().size(16.0));
                ui.label(RichText::new(&d.name).color(pal().muted));
                ui.add_space(8.0);
                if d.loading {
                    match &d.error {
                        Some(e) => ui.colored_label(pal().error_dialog, e),
                        None => ui.label(RichText::new("Loading…").color(pal().muted)),
                    };
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        decision = Some(false);
                    }
                    return;
                }
                if busy {
                    ui.label(RichText::new("Another change to this channel is still being saved.").color(pal().muted));
                }
                ui.label(RichText::new("Desktop notifications").strong());
                for l in [Level::Default, Level::All, Level::Mention, Level::Nothing] {
                    let text = if l == Level::Default { format!("Default ({global})") } else { level_name(l).to_string() };
                    ui.radio_value(&mut d.draft.desktop, l, text);
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Mark the channel unread for").strong());
                ui.radio_value(&mut d.draft.mark_mentions_only, false, "All new messages");
                ui.radio_value(&mut d.draft.mark_mentions_only, true, "Only mentions (muted)");
                ui.add_space(8.0);
                let mut ignore = match d.draft.ignore {
                    Ignore::On => true,
                    Ignore::Off => false,
                    Ignore::Default => d.draft.mark_mentions_only,
                };
                if ui.checkbox(&mut ignore, "Ignore @channel, @here and @all").changed() {
                    d.draft.ignore = if ignore { Ignore::On } else { Ignore::Off };
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Close").on_hover_text("Close without saving").clicked() {
                        decision = Some(false);
                    }
                    if ui.add_enabled(!busy, egui::Button::new(RichText::new("Save").color(pal().on_accent).strong()).fill(pal().accent)).clicked() {
                        decision = Some(true);
                    }
                });
            });
        match decision {
            Some(true) if !self.can_save(&d.id) => self.notif.dialog = Some(d), // keep the edits
            Some(true) => self.save_notif(d.id, d.orig, d.draft),
            Some(false) => {}
            // a click outside does not close it (unsaved edits would be lost); Esc and Close do
            None if ui.input(|i| i.key_pressed(egui::Key::Escape)) => {}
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
