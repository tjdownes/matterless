// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Notification preferences (spec 043): my per-channel settings, my global ones, the "Notification preferences" dialog, and applying the
//! rules in `notify::decide` to a live post. This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use notify::{ChannelProps, Ignore, Incoming, Level, Prefs, Thread, Verdict};

/// The open dialog: the channel and the settings as edited so far.
struct Dialog {
    id: String,
    name: String,
    draft: ChannelProps,
}

/// Everything about notification settings that lives for one session.
#[derive(Default)]
pub struct NotifState {
    /// My global settings, compiled when my user arrives (or changes).
    pub prefs: Prefs,
    /// My settings for the channels of the current team that differ from the defaults (rebuilt at every refresh).
    member: HashMap<String, ChannelProps>,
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

impl App {
    /// My settings for a channel. The mute state is the sidebar's (`fav.muted`), the one source for `mark_unread`.
    fn props_of(&self, id: &str) -> ChannelProps {
        ChannelProps { mark_mentions_only: self.fav.muted.contains(id), ..self.notif.member.get(id).copied().unwrap_or_default() }
    }

    /// Take the settings from a fresh list of my memberships; a channel whose save is in flight keeps what I set.
    pub fn notif_apply_members(&mut self, ms: &[Member]) {
        let keep: HashMap<String, ChannelProps> = self.notif.member.iter().filter(|(id, _)| self.fav.is_busy(&format!("mute:{id}"))).map(|(k, v)| (k.clone(), *v)).collect();
        let fresh = ms.iter().filter(|m| !self.fav.is_busy(&format!("mute:{}", m.channel_id))).map(|m| (m.channel_id.clone(), ChannelProps::from_map(m.notify_props.as_ref())));
        self.notif.member = fresh.filter(|(_, p)| *p != ChannelProps { mark_mentions_only: p.mark_mentions_only, ..Default::default() }).take(FLAGS_MAX).chain(keep).collect();
    }

    /// What a live post does for me, by my channel and global settings.
    pub fn verdict(&self, p: &Post, direct: bool) -> Verdict {
        let me = self.my_id();
        let thread = if p.root_id.is_empty() {
            Thread::None
        } else if self.posts.iter().any(|x| x.id == p.root_id && x.user_id == me) {
            Thread::Mine
        } else if self.posts.iter().any(|x| x.root_id == p.root_id && x.user_id == me) {
            Thread::Joined
        } else {
            Thread::None
        };
        notify::decide(&Incoming { message: &p.message, mine: p.user_id == me, direct, thread }, &self.props_of(&p.channel_id), &self.notif.prefs)
    }

    pub fn open_notif_dialog(&mut self, id: String) {
        if safe_id(&id).is_err() {
            return;
        }
        let name = self.channels.iter().find(|c| c.id == id).map(|c| clean_name(&self.label(c))).unwrap_or_default();
        self.notif.dialog = Some(Dialog { draft: self.props_of(&id), id, name });
    }

    fn save_notif(&mut self, id: String, draft: ChannelProps) {
        let key = format!("mute:{id}");
        if self.fav.is_busy(&key) {
            self.status = "Another change to this channel is still being saved.".into();
            return;
        }
        let prev = self.props_of(&id);
        self.fav.begin(key);
        self.notif.member.insert(id.clone(), draft);
        self.set_muted_here(&id, draft.mark_mentions_only);
        self.cmd(Cmd::NotifyProps { id, props: draft, prev });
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
        let global = level_name(self.notif.prefs.desktop());
        let mut decision = None;
        let resp = egui::Modal::new(ui.make_persistent_id("notif_dialog"))
            .frame(egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui.label(RichText::new("Notification preferences").strong().size(16.0));
                ui.label(RichText::new(&d.name).color(MUTED));
                ui.add_space(8.0);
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
                    if ui.button("Cancel").clicked() {
                        decision = Some(false);
                    }
                    if ui.add(egui::Button::new(RichText::new("Save").color(ON_ACCENT).strong()).fill(ACCENT)).clicked() {
                        decision = Some(true);
                    }
                });
            });
        match decision {
            Some(true) => self.save_notif(d.id, d.draft),
            Some(false) => {}
            None if resp.should_close() => {}
            None => self.notif.dialog = Some(d),
        }
    }
}
