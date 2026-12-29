// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events that are answers for a window or a list (pinned and saved, files, preferences, threads, categories, teams, channels, profile, details,
//! direct messages): each is one call to the handler of its module.

use super::*;

impl App {
    pub(crate) fn on_window_event(&mut self, e: Evt) {
        match e {
            Evt::Resolved { post, result } => self.on_resolved(post, result),
            Evt::Located { link, result } => self.on_located(link, result),
            Evt::PinResult { id, pin, error } => self.on_pin_result(id, pin, error),
            Evt::FlagResult { id, on, error } => self.on_flag_result(id, on, error),
            Evt::PinnedList { channel, result } => self.on_pinned_list(channel, result),
            Evt::Saved { saving, life, result } => self.on_saved(&saving, life, result),
            Evt::ChannelFiles { channel, page, seq, result } => self.on_channel_files(channel, page, seq, result),
            Evt::FilesFound { channel, seq, result } => self.on_files_found(channel, seq, result),
            Evt::PostKinds { seq, ids, result } => self.on_post_kinds(seq, &ids, result),
            Evt::FileText { id, life, result } => self.on_file_text(id, life, result),
            Evt::Pdf { id, life, ask, result } => self.on_pdf(&id, life, ask, result),
            Evt::PublicLink { life, seq, result } => self.on_public_link(life, seq, result),
            Evt::SavedList { team, page, result } => self.on_saved_list(team, page, result),
            Evt::Flags(r) => self.on_flags(r),
            Evt::Prefs(r) => self.on_prefs(r),
            Evt::PrefsPut { cat, items, error } => self.on_prefs_put(cat, items, error),
            Evt::NotifyPatched(result) => self.on_notify_patched(result),
            Evt::ThreadsList { team, seq, before, result } => self.on_threads_list(team, seq, before, result),
            Evt::ThreadInfo { team, id, following } => self.on_thread_info(team, id, following),
            Evt::ThreadDone { team, act, id, error } => self.on_thread_done(team, act, id, error),
            Evt::ThreadsStale => self.threads_stale(),
            Evt::ConvShow { name, show, seq, error } => self.on_conv_show(name, show, seq, error),
            Evt::PrefsLive(list, deleted) => self.on_prefs_live(list, deleted),
            Evt::MemberMuted(id, user, p) => self.on_member_props(&id, &user, p),
            Evt::Away(seq, r) => self.on_away(seq, r),
            Evt::EmojiLive(e) => self.on_emoji_live(e),
            Evt::FavoriteResult { id, on, error } => self.on_favorite_result(id, on, error),
            Evt::MuteResult { id, on, error } => self.on_mute_result(id, on, error),
            Evt::NotifyResult { id, prev, error } => self.on_notify_result(id, prev, error),
            Evt::NotifyLoaded { id, result } => self.on_notify_loaded(id, result),
            Evt::Favs(r) => self.on_favs(r),
            Evt::Cats { team, life, result } => self.on_cats(team, life, result),
            Evt::CatDone { team, life, error } => self.on_cat_done(team, life, error),
            Evt::CatsStale(team) => {
                if !self.settings.categories_on() {
                    self.reload_favs();
                } else if team.is_empty() || self.team_id() == Some(team.as_str()) {
                    self.cats_request();
                }
            }
            Evt::Browse { team, term, page, seq, result } => self.on_browse(team, term, page, seq, result),
            Evt::ChanCounts { win, counts } => self.on_chan_counts(win, counts),
            Evt::TeamUnread(m) => self.on_team_unread(m),
            Evt::TeamPost(p) => self.on_team_post(p),
            Evt::TeamMuted(team, muted) => self.on_team_muted(team, muted),
            Evt::TeamsNow(t, note) => self.on_teams_now(t, note),
            Evt::TeamsOrderRead(order) => self.team_state.order = order,
            Evt::TeamsOrderSaved { order, error } => self.on_team_order_saved(order, error),
            Evt::TeamsFailed(e) => self.on_teams_failed(e),
            Evt::TeamBrowse(r) => self.on_team_browse(r),
            Evt::TeamDone { act, team, result } => self.on_team_done(act, team, result),
            Evt::TeamAns { seq, team, req, result } => self.on_team_ans(seq, team, req, result),
            Evt::TeamEvent(e) => self.on_team_event(e),
            Evt::ChanDone { team, act, id, result } => self.on_chan_done(team, act, id, result),
            Evt::Profile { id, result } => self.on_profile(id, result),
            Evt::ProfileSeen { id, at } => self.on_profile_seen(id, at),
            Evt::MayAddTo(team, result) => self.on_may_add_to(&team, result),
            Evt::ProfileDmFailed { id, error } => self.on_profile_dm_failed(id, error),
            Evt::MyProfile(r) => self.on_my_profile(r),
            Evt::Security(seq, reply) => self.on_security(seq, reply),
            Evt::PictureSet(r) => self.on_picture_set(r),
            Evt::EmojiAdded(r) => self.on_emoji_added(r),
            Evt::EmojiDeleted(id, r) => self.on_emoji_deleted(id, r),
            Evt::Details { id, seq, result } => self.on_details(id, seq, result),
            Evt::Patched { id, win, result } => self.on_patched(id, win, result),
            Evt::Converted { id, win, result } => self.on_converted(id, win, result),
            Evt::Archived { team, seq, result } => self.on_archived(team, seq, result),
            Evt::Restored { team, id, win, result } => self.on_restored(team, id, win, result),
            Evt::ChannelsStale(u, t, c, lost) => {
                self.chan.owed |= crate::channels::stale_for(u.as_deref(), t.as_deref(), self.my_id(), self.team_id());
                if let Some(c) = c {
                    self.details_stale(&c);
                    if lost && u.is_none_or(|u| u == self.my_id()) {
                        self.lose_copy(c);
                    }
                }
            }
            Evt::MemberDone { channel, win, user, act, error } => self.on_member_done(channel, win, user, act, error),
            Evt::GroupConverted { id, win, team, result } => self.on_group_converted(id, win, team, result),
            Evt::Dm(c) => self.on_dm_opened(c),
            Evt::DmPeople { seq, result } => self.on_dm_people(seq, result),
            Evt::DmDone { seq, result } => self.on_dm_done(seq, result),
            _ => {}
        }
    }
}
