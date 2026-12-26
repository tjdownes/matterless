// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! `App::drain`: the events of the worker, applied one by one. Each family has its handlers in `drain_*.rs`; this is the receive loop, the
//! gate that drops late events of a session that ended, and the dispatch.

use super::*;

impl App {
    pub(crate) fn drain(&mut self) {
        self.servers.set_level(self.alerts, self.settings.notify);
        self.drain_attach();
        self.pump_uploads();
        while let Ok(mut e) = self.rx.try_recv() {
            self.seal_event(&mut e);
            // Late events from a session that was just signed out must not repopulate the UI.
            // Late events of a session that was signed out, and of a sign-in the user gave up on or replaced, are dropped.
            if !self.gate.admit(self.logged_in, ev_kind(&e)) {
                continue;
            }
            match e {
                Evt::Session { server, token } => self.on_session(server, token, store::token_set),
                Evt::SsoOptions(r) => self.on_sso_options(r),
                Evt::Attempt(_) => {} // recorded by `gate.admit`
                Evt::Stored(r) => self.on_stored(r),
                Evt::ServerUnread(server, u) => self.on_server_unread(server, u),
                Evt::ServerEnded(server, why) => self.on_server_ended(server, why),
                Evt::ServerPost(n) => self.on_server_post(*n),
                Evt::Update { manual, result } => self.on_update(manual, result),
                Evt::UpdateStaged(job, result) => self.on_update_staged(job, result),
                Evt::ResumeFailed { url, error, expired, pat, unreachable } => self.on_resume_failed(url, error, expired, pat, unreachable),
                Evt::SendFailed { channel, root, msg, error, send_id } => self.on_send_failed(channel, root, msg, error, send_id),
                Evt::Resync => self.on_resync(),
                Evt::DraftsFetched { team, result } => self.on_drafts_fetched(team, result),
                Evt::DraftSaved { key, sent, result } => {
                    if let Ok(at) = result {
                        self.dsync.stamps.insert(key.clone(), at);
                    }
                    self.on_draft_saved(key, sent, result.err());
                }
                Evt::DraftLive(deleted, d) => self.on_draft_live(deleted, *d),
                Evt::Retry(n) => self.on_retry(n),
                Evt::OpenChannel { user, channel, root } => self.on_open_channel(user, channel, root),
                Evt::SessionEnded => self.on_session_ended(),
                Evt::LogoutFailed(e) => self.on_logout_failed(&e),
                Evt::EmojiAnim(id, a) if self.logged_in => self.on_emoji_anim(id, a),
                Evt::EmojiAnim(..) => {}
                Evt::Animation(id, anim) => self.on_animation(id, anim),
                Evt::Picture(key, picture) => self.on_picture(key, picture),
                Evt::PictureLater(key) => self.on_picture_later(key),
                Evt::VideoMedia(id, media) => self.on_video_media(id, media),
                Evt::CustomEmoji(r) if self.logged_in => {
                    self.custom.set_list(r);
                    self.prepared.borrow_mut().clear(); // which `:name:`s are pictures has changed
                    if self.custom.reread_if_stale() {
                        self.cmd(Cmd::CustomEmoji);
                    }
                }
                Evt::CustomEmoji(_) => {}
                Evt::VideoLength(id, ms) => { self.video_len.insert(id, ms); }
                Evt::PostEdited(p) => self.on_edited(p),
                Evt::Ephemeral(p) => self.on_ephemeral(p),
                Evt::PostDeleted(id, event_root) => self.drop_post(id, event_root),
                Evt::Deleted(drops, list) => self.on_deleted(drops, list),
                Evt::ReactionChanged(add, r) => self.apply_reaction_everywhere(&r, add),
                Evt::Recent(l) if self.logged_in => self.on_recent(l),
                Evt::Recent(_) => {}
                Evt::StatusFailed(e) => self.on_status_failed(e),
                Evt::UserProps(id, c, me) => {
                    self.on_my_props(me);
                    self.on_user_props(id, c);
                }
                Evt::CustomDone { result, set } => self.on_custom_result(result, set),
                Evt::Statuses(list) => self.on_statuses(list),
                Evt::Typing(channel, user, arrived) => self.on_typing(channel, user, arrived),
                Evt::Sched(ans) if self.logged_in => self.on_scheduled(ans),
                Evt::SchedStale => self.sched.stale = true,
                Evt::Bookmarks { channel, ans } => self.on_bookmarks(channel, ans),
                Evt::BookmarksStale(channel) => self.on_bookmarks_stale(&channel),
                Evt::Caps(c) => {
                    if latex::enable(&self.ctx, c.latex, c.inline_latex) {
                        self.prepared.borrow_mut().clear(); // `$...$` in messages is prepared differently
                    }
                    (self.burn.secs, self.caps, self.crt_owed) = (c.burn_secs, c, None);
                }
                Evt::BurnOffered(on, secs) => (self.caps.burn, self.caps.burn_secs, self.burn.secs) = (on, secs, secs),
                Evt::BurnInfo { channel, members, server_now } => self.on_burn_info(channel, members, server_now),
                Evt::BurnRead(id, who) => self.on_burn_read(&id, &who),
                Evt::BurnAllRead(id, at) => self.on_burn_all_read(&id, at),
                Evt::ActDone(id, what) => { self.burn.act_busy.remove(&(id, what)); }
                Evt::Revealed(p, server_now) => self.on_revealed(p, server_now),
                Evt::Notice(text) if text == crate::forward::REMINDER_SET => self.notice(text),
                Evt::Notice(text) => self.status = text,
                Evt::AckChanged(add, a) => self.on_ack_changed(add, a),
                Evt::ReactionDone(r) => { self.reactions_in_flight.finish(&r); }
                Evt::ReactionFailed { reaction, add, error } => self.on_reaction_failed(reaction, add, error),
                Evt::EditFailed { id, message, error } => self.on_edit_failed(id, message, error),
                Evt::NamesFailed(ids) => self.on_names_failed(ids),
                Evt::Me(m) => self.on_me(m),
                Evt::AdminAccess { epoch, result } => self.on_admin_access(epoch, result),
                Evt::Rights { user, channel, result } => self.on_rights(user, channel, result),
                Evt::History { seq, result } => self.on_history(seq, result),
                Evt::AdminUsers { epoch, seq, result } => self.on_admin_users(epoch, seq, result),
                Evt::AdminStats { epoch, seq, result } => self.on_admin_stats(epoch, seq, result),
                Evt::AdminReports { epoch, seq, result } => self.on_admin_reports(epoch, seq, result),
                Evt::AdminSchemes { epoch, seq, result } => self.on_admin_schemes(epoch, seq, result),
                Evt::AdminConfig { epoch, seq, result } => self.on_admin_config(epoch, seq, result),
                Evt::AdminUserWrote { epoch, id, result, detail } => self.on_admin_user_wrote(epoch, id, result, detail),
                Evt::AdminTeams { epoch, seq, result } => self.on_admin_teams(epoch, seq, result),
                Evt::AdminChannels { epoch, seq, result } => self.on_admin_channels(epoch, seq, result),
                Evt::AdminMembers { epoch, seq, result } => self.on_admin_members(epoch, seq, result),
                Evt::AdminSpaceWrote { epoch, space, id, result, fresh } => self.on_admin_space_wrote(epoch, space, id, result, fresh),
                Evt::AdminHooks { epoch, seq, result } => self.on_admin_hooks(epoch, seq, result),
                Evt::AdminAccounts { epoch, seq, result } => self.on_admin_accounts(epoch, seq, result),
                Evt::AdminOauth { epoch, seq, result } => self.on_admin_oauth(epoch, seq, result),
                Evt::AdminPlugins { epoch, seq, result } => self.on_admin_plugins(epoch, seq, result),
                Evt::Teams(t) => self.on_teams(t),
                Evt::Channels(team, c) if self.team_id() == Some(team.as_str()) => self.on_channels(c),
                Evt::CommandList(team, list) => self.on_command_list(team, list),
                Evt::CommandDone(team, place, trigger, out) => self.on_command_done(team, place, trigger, out),
                Evt::Dialog(r) if self.logged_in => self.interact.arrived(*r),
                Evt::ActionDone(click, result) if self.logged_in => self.on_action_done(*click, result),
                Evt::DialogAnswer(seq, result) => self.on_dialog_answer(seq, result),
                Evt::DialogLookup(seq, result) => self.on_dialog_lookup(seq, result),
                Evt::DialogExecuted(seq, result) => self.on_dialog_executed(seq, result),
                Evt::Posts(ch, p) if self.current.as_deref() == Some(&ch) => self.on_posts(p),
                // Only the answer to the request we are waiting for: a late page from before a channel switch would leave a hole.
                Evt::Older(ch, before, p) if self.loading_older.as_deref() == Some(before.as_str()) && self.current.as_deref() == Some(&ch) => self.on_older(p),
                Evt::OlderFailed(ch, before, error) if self.loading_older.as_deref() == Some(before.as_str()) && self.current.as_deref() == Some(&ch) => self.on_older_failed(error),
                Evt::Around { channel, post, result } => self.on_around(&channel, &post, result),
                Evt::Newer { channel, after, result } => self.on_newer(&channel, &after, result),
                Evt::ThreadPage { root, from, result } => self.on_thread_page(&root, from, result),
                Evt::ThreadPosts(root, cap, fetch) => self.on_thread_posts(root, cap, fetch),
                Evt::ThreadFailed(root, error) => self.on_thread_failed(root, error),
                Evt::Members(team, ms) if self.team_id() == Some(team.as_str()) => self.on_members(ms),
                Evt::Viewed(channel, prev) => self.on_viewed(&channel, prev),
                Evt::UnreadAt(channel, at) => self.on_unread_at(&channel, at, false),
                Evt::UnreadResult { id, channel, result } => self.on_unread_result(id, channel, result),
                Evt::Uploaded { uid, attempt, result } => self.on_uploaded(uid, attempt, result),
                Evt::Thumb { uid, image } => self.on_thumb(uid, image),
                Evt::Posted(p, send_id) => self.on_post_sent(p, send_id),
                Evt::PostedLive(p, kind) => self.on_posted(p, Some(kind)),
                Evt::People(q, users) => self.on_people(q, users),
                Evt::Completed { seq, found } => self.on_completed(seq, found),
                Evt::SuggestedPeople(prefix, users) => self.on_suggested_people(prefix, users),
                Evt::SearchResults { team, terms, all, page, result } => self.on_search_results(team, terms, all, page, result),
                Evt::Names(ns) => self.names.extend(ns),
                Evt::Deactivated(ids) => self.deactivated.extend(ids),
                Evt::CustomStatuses(l) => l.into_iter().for_each(|(id, c)| self.cstat.note(&id, Some(c))),
                Evt::Err(e) => self.on_err(e),
                other => self.on_window_event(other),
            }
        }
        self.tell_missed();
        self.sync_drafts();
        self.draft_sync_tick();
        self.sched_sync();
        self.flush_remembered(false);
        self.flush_prefs(false);
        if self.recent_dirty && self.recent_loaded && self.now - self.recent_saved_at > 2.0 {
            self.recent_dirty = false;
            self.recent_saved_at = self.now;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent)));
        }
        self.flush_lookups();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::{AtomicBool, Ordering}, mpsc::sync_channel};

    fn state(app: &App) -> (usize, Option<String>, String, usize) {
        (app.channels.len(), app.current.clone(), app.status.clone(), app.posts.len())
    }

    #[test]
    fn an_unconfirmed_sign_out_keeps_what_sign_out_had_said() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        app.status = "Unsent drafts could not be removed.".into();
        app.on_logout_failed("offline");
        assert!(app.status.starts_with("Signed out here") && app.status.ends_with("(Unsent drafts could not be removed.)"), "{}", app.status);
    }

    /// mtl-3pp.3: a late answer of a session that was signed out must not change a later session. Two layers hold it: the worker's channel
    /// of a session goes silent when the session stops (`Out::gated`), and the gate here drops what is still queued while nobody is signed in.
    #[test]
    fn a_late_answer_of_an_ended_session_is_dropped_and_the_next_session_is_heard() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        let (tx, rx) = sync_channel(16);
        app.rx = rx;
        app.logged_in = false; // what `sign_out_keeping` leaves
        let before = state(&app);
        let late = demo::channels().remove(0);
        tx.send(Evt::Dm(late.clone())).unwrap();
        tx.send(Evt::Notice("late".into())).unwrap();
        app.drain();
        assert_eq!(state(&app), before, "signed out: nothing of the old session applies");
        // the next sign-in: its marker passes, and until its first answer arrives the old session's stragglers are still dropped
        let n = app.gate.next();
        tx.send(Evt::Attempt(n)).unwrap();
        tx.send(Evt::Dm(late)).unwrap();
        app.drain();
        assert_eq!(state(&app), before, "a sign-in that has not answered yet is not signed in");
        tx.send(Evt::Teams(vec![])).unwrap();
        tx.send(Evt::Notice("fresh".into())).unwrap();
        app.drain();
        assert!(app.logged_in);
        assert_eq!(app.status, "fresh", "the new session is heard");
    }

    #[test]
    fn a_late_error_of_an_ended_session_is_not_shown_on_the_login_form() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        let (tx, rx) = sync_channel(4);
        app.rx = rx;
        let n = app.gate.next();
        tx.send(Evt::Attempt(n)).unwrap();
        app.drain();
        app.sign_out_keeping(true, Cmd::Abandon);
        app.status.clear();
        tx.send(Evt::Err("a failed send".into())).unwrap();
        app.drain();
        assert_eq!(app.status, "");
        let n = app.gate.next();
        tx.send(Evt::Attempt(n)).unwrap();
        tx.send(Evt::Err("wrong password".into())).unwrap();
        app.drain();
        assert!(app.status.contains("wrong password"), "{}", app.status);
    }

    #[test]
    fn the_channel_of_a_stopped_session_goes_silent() {
        let (tx, rx) = sync_channel(4);
        let stop = Arc::new(AtomicBool::new(false));
        let out = worker::Out(tx, egui::Context::default(), None).gated(&stop);
        out.send(Evt::Notice("live".into()));
        assert!(matches!(rx.try_recv(), Ok(Evt::Notice(t)) if t == "live"));
        stop.store(true, Ordering::Relaxed);
        out.send(Evt::Notice("late".into()));
        assert!(rx.try_recv().is_err(), "a late answer must not reach the next session");
    }
}
