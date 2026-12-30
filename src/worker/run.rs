// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What each `Cmd` does, one function per family. `handle` hands every command to its family and says which run in order.

use super::*;
use crate::details::MemberAct;
use crate::history;
use crate::scheduled::Op;
use crate::{admin, bookmarks, categories, channels::ChanAct, commands, complete, details, embeds, files, serverprefs, teams::TeamAct, threads};

/// Messages and threads as they are read, written and changed. The ones without `bg` are the ordered ones.
pub(super) fn messages(cmd: Cmd, c: &Session, out: &Out, ended: &dyn Fn() -> bool) -> Result<(), Box<dyn Error>> {
    match cmd {
        Cmd::EditPost { id, message } => match c.edit_post(&id, &message) {
            Ok(p) => out.send(Evt::PostEdited(p)),
            Err(e) => out.send(Evt::EditFailed { id, message, error: e.to_string() }),
        },
        Cmd::React { reaction, add } => {
            let done = if add { c.add_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) } else { c.remove_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) };
            match done {
                Ok(()) => out.send(Evt::ReactionDone(reaction)),
                Err(e) => out.send(Evt::ReactionFailed { reaction, add, error: e.to_string() }),
            }
        }
        Cmd::Sched(Op::List { team }) => {
            bg(c, out, fail!(team; |e| Evt::Sched(Op::List { team }.failed(&e))), move |c, out| out.send(Evt::Sched(crate::scheduled::run(c, Op::List { team }))));
        }
        Cmd::Sched(op) => out.send(Evt::Sched(crate::scheduled::run(c, op))),
        Cmd::Remind { me, post, at } => out.send(Evt::Notice(crate::forward::reminder_status(c.remind(&me, &post, at).map_err(|e| e.to_string())))),
        Cmd::Ack { me, post, add } => {
            match c.ack(&me, &post, add) {
                Ok(()) => out.send(Evt::AckChanged(add, priority::Ack { user_id: me, post_id: post.clone(), acknowledged_at: 0 })),
                Err(e) => out.send(Evt::Notice(format!("Could not change your acknowledgement: {e}"))),
            }
            out.send(Evt::ActDone(post, "ack"));
        }
        Cmd::Reveal(id) => {
            match c.reveal(&id) {
                Ok((p, now)) => out.send(Evt::Revealed(Box::new(p), now)),
                Err(e) => out.send(Evt::Notice(format!("Could not open the message: {e}"))),
            }
            out.send(Evt::ActDone(id, "reveal"));
        }
        Cmd::MemberCount(channel) => {
            let ch = channel.clone();
            bg_rest(c, out, fail!(channel; |_e| Evt::BurnInfo { channel, members: 0, server_now: None }), move |c, out| {
                let (members, server_now) = c.member_count(&ch).unwrap_or((0, None));
                out.send(Evt::BurnInfo { channel: ch, members, server_now });
            });
        }
        Cmd::Burn(id) => {
            match c.burn(&id) {
                Ok(()) => out.send(Evt::PostDeleted(id.clone(), String::new())),
                Err(e) => out.send(Evt::Notice(format!("Could not burn or delete the message for everyone: {e}"))),
            }
            out.send(Evt::ActDone(id, "burn"));
        }
        Cmd::DeletePost(id) => match c.delete_post(&id) {
            Ok(()) => out.send(Evt::PostDeleted(id, String::new())),
            Err(e) => out.send(Evt::Err(format!("Could not delete the message: {e}"))),
        },
        Cmd::History { seq, post } => {
            bg(c, out, fail!(; |e| Evt::History { seq, result: Err(e) }), move |c, out| out.send(Evt::History { seq, result: history::load_versions(c, &post) }));
        }
        Cmd::Resolve(id) => out.send(Evt::Resolved { result: c.post_by_id(&id).map_err(|e| e.to_string()), post: id }),
        Cmd::Locate { team, link } => out.send(Evt::Located { result: c.locate(&team, &link).map_err(|e| e.to_string()), link }),
        Cmd::Deleted { channel, since, drops } => out.send(Evt::Deleted(drops, c.deleted_since(&channel, since)?)),
        Cmd::Posts(ch) => out.send(Evt::Posts(ch.clone(), c.posts(&ch)?)),
        Cmd::Send { channel, root, msg, files, opts, pending_id, send_id } => match c.send_unless(ended, &channel, &root, &msg, &attach::ids(&files), &opts, &pending_id) {
            Ok(p) => out.send(Evt::Posted(priority::confirmed(p, |p| priority::unapplied(&opts, p).is_some(), |p| c.post_by_id(&p.id).ok()), send_id)),
            Err(e) => out.send(Evt::SendFailed { channel, root, msg, error: e.to_string(), send_id }),
        },
        // in the pool: the window takes only the answer it still waits for, so nothing depends on the order
        Cmd::Older { channel, before } => {
            bg(c, out, fail!(channel, before; |e| Evt::OlderFailed(channel, before, e)), move |c, out| match c.posts_before(&channel, &before) {
                Ok(p) => out.send(Evt::Older(channel, before, p)),
                Err(e) => out.send(Evt::OlderFailed(channel, before, e.to_string())),
            });
        }
        Cmd::Around { channel, post } => {
            bg(c, out, fail!(channel, post; |e| Evt::Around { channel, post, result: Err(e) }), move |c, out| {
                out.send(Evt::Around { result: c.posts_around(&channel, &post).map_err(|e| e.to_string()), channel, post });
            });
        }
        Cmd::Newer { channel, after } => {
            bg(c, out, fail!(channel, after; |e| Evt::Newer { channel, after, result: Err(e) }), move |c, out| {
                out.send(Evt::Newer { result: c.posts_after(&channel, &after).map_err(|e| e.to_string()), channel, after });
            });
        }
        Cmd::ThreadPage { root, from } => out.send(Evt::ThreadPage { result: c.thread_page(&root, from.as_ref().map(|(id, at)| (id.as_str(), *at))).map_err(|e| e.to_string()), root, from }),
        Cmd::Thread(root, cap) => match c.thread(&root, cap) {
            Ok(f) => out.send(Evt::ThreadPosts(root, cap, f)),
            Err(e) => out.send(Evt::ThreadFailed(root, e.to_string())),
        },
        _ => unreachable!("not a command of this family"),
    }
    Ok(())
}

/// Read marks and followed threads.
pub(super) fn unread(cmd: Cmd, c: &Session, out: &Out) -> Result<(), Box<dyn Error>> {
    match cmd {
        Cmd::Read(ch) => out.send(Evt::Viewed(ch.clone(), c.mark_read(&ch)?)),
        // inline, so it is ordered after the `Read` before it (a read mark must not overtake a mark as unread); own result event
        Cmd::SetUnread { me, id, channel } => {
            let result = c.set_unread(&me, &id).map_err(|e| e.to_string());
            out.send(Evt::UnreadResult { id, channel, result });
        }
        Cmd::SetUnreadLast { me, channel } => {
            let id = format!("last:{channel}");
            let result = c.posts(&channel).map_err(|e| e.to_string()).and_then(|p| p.last().map(|p| p.id.clone()).ok_or_else(|| "the channel has no messages".to_string())).and_then(|post| c.set_unread(&me, &post).map_err(|e| e.to_string()));
            out.send(Evt::UnreadResult { id, channel, result });
        }
        // inline like `SetUnread`, so a read mark sent before a "mark as unread" cannot land after it
        Cmd::ThreadRead { team, id, at } => {
            let error = c.thread_read(&team, &id, at).err().map(|e| e.to_string());
            out.send(Evt::ThreadDone { team, act: threads::Act::Read, id, error });
        }
        Cmd::ThreadUnread { team, id, post } => {
            let error = c.thread_unread(&team, &id, &post).err().map(|e| e.to_string());
            out.send(Evt::ThreadDone { team, act: threads::Act::Unread, id, error });
        }
        // collapsed reply threads: like pins, in the pool with their own result events
        Cmd::ThreadsList { team, seq, before, unread } => {
            bg(c, out, fail!(team, before; |e| Evt::ThreadsList { team, seq, before, result: Err(e) }), move |c, out| {
                let result = c.threads_page(&team, &before, unread).map(|v| threads::parse(&v)).map_err(|e| e.to_string());
                out.send(Evt::ThreadsList { team, seq, before, result });
            });
        }
        Cmd::ThreadInfo { team, id } => {
            bg_rest(c, out, fail!(team, id; |_e| Evt::ThreadInfo { team, id, following: Some(false) }) /* a failed marker: not probed again in a loop */, move |c, out| {
                let following = match c.thread_info(&team, &id) {
                    // the server answers only for a thread I follow (its answer has no flag saying so), else 404
                    Ok(_) => Some(true),
                    Err(e) if crate::api::status(&e.to_string()) == Some(404) => Some(false),
                    Err(_) => None,
                };
                out.send(Evt::ThreadInfo { team, id, following });
            });
        }
        Cmd::ThreadFollow { team, id, on } => {
            bg(c, out, fail!(team, id; |e| Evt::ThreadDone { team, act: threads::Act::Follow(on), id, error: Some(e) }), move |c, out| {
                let error = c.thread_follow(&team, &id, on).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::Follow(on), id, error });
            });
        }
        Cmd::ThreadsReadAll(team) => {
            bg(c, out, fail!(team; |e| Evt::ThreadDone { team, act: threads::Act::ReadAll, id: String::new(), error: Some(e) }), move |c, out| {
                let error = c.threads_read_all(&team).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::ReadAll, id: String::new(), error });
            });
        }
        _ => unreachable!("not a command of this family"),
    }
    Ok(())
}

/// Search, pins, saved messages and drafts.
pub(super) fn lists(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        // user-triggered and possibly slow: in the pool, with its own result event
        Cmd::SearchPosts { team, terms, all, page, tz_offset } => {
            bg(c, out, fail!(team, terms; |e| Evt::SearchResults { team, terms, all, page, result: Err(e) }), move |c, out| {
                let result = c.search_posts(if all { None } else { Some(&team) }, &terms, page, all, tz_offset).map_err(|e| e.to_string());
                out.send(Evt::SearchResults { team, terms, all, page, result });
            });
        }
        // pins and saves: user-triggered and possibly slow, so in the pool with their own failure events (a refusal must
        // never reset the busy flags of a send or a page load that is in flight)
        Cmd::Pin { id, pin } => {
            bg(c, out, fail!(id; |e| Evt::PinResult { id, pin, error: Some(e) }), move |c, out| {
                let error = c.pin_post(&id, pin).err().map(|e| e.to_string());
                out.send(Evt::PinResult { id, pin, error });
            });
        }
        Cmd::Flag { me, id, on } => {
            bg(c, out, fail!(id; |e| Evt::FlagResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_flag(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FlagResult { id, on, error });
            });
        }
        Cmd::PinnedList(channel) => {
            bg(c, out, fail!(channel; |e| Evt::PinnedList { channel, result: Err(e) }), move |c, out| {
                let result = c.pinned_posts(&channel).map_err(|e| e.to_string());
                out.send(Evt::PinnedList { channel, result });
            });
        }
        Cmd::SavedList { team, page } => {
            bg(c, out, fail!(team; |e| Evt::SavedList { team, page, result: Err(e) }), move |c, out| {
                let result = c.flagged_posts(&team, page).map_err(|e| e.to_string());
                out.send(Evt::SavedList { team, page, result });
            });
        }
        Cmd::DraftsFetch(team) => {
            bg(c, out, fail!(team; |e| Evt::DraftsFetched { team, result: Err(e) }), move |c, out| {
                // without the setting it is not known what a missing draft means: then no list either (asked again later)
                let result = c.burn_offered().ok_or_else(|| "the server's settings could not be read".to_string()).and_then(|(on, secs)| {
                    out.send(Evt::BurnOffered(on, secs));
                    c.drafts(&team).map_err(|e| e.to_string())
                });
                out.send(Evt::DraftsFetched { team, result });
            });
        }
        Cmd::DraftSave { key, channel, root, draft } => {
            let (k, sent) = (key.clone(), draft.clone());
            bg(c, out, fail!(k, sent; |e| Evt::DraftSaved { key: k, sent, result: Err(e) }), move |c, out| {
                let result = c.save_draft(&channel, &root, draft.as_ref()).map_err(|e| e.to_string());
                out.send(Evt::DraftSaved { key, sent: draft, result });
            });
        }
        Cmd::Flags => {
            bg(c, out, fail!(; |e| Evt::Flags(Err(e))), move |c, out| out.send(Evt::Flags(c.flagged_ids().map_err(|e| e.to_string()))));
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// Pictures, videos, files.
pub(super) fn files(cmd: Cmd, session: &Session, out: &Out) {
    let (c, stop) = (session, &session.stop);
    match cmd {
        Cmd::Media(key) => {
            let queue = match key {
                Key::Avatar(_) | Key::TeamIcon(..) => &session.media,
                Key::Picture(ref id) if embeds::direct_target(id).is_some() => &session.media_direct,
                Key::Picture(_) | Key::Gif(_) | Key::Tile(_) | Key::Thumb(_) => &session.media_pictures,
                Key::Video(_) => &session.media_video,
                Key::Emoji(_) => &session.media_emoji,
            };
            let _ = queue.send(key);
        }
        Cmd::Sharp(job) => {
            let _ = session.sharp.send(job);
        }
        Cmd::PlayVideo { id, size, burn, closed } => {
            let _ = session.play_video.send(crate::mediathreads::Play { id, size, burn, closed });
        }
        Cmd::ForgetVideos(ids) => crate::mediathreads::forget_videos(&session.videos, ids),
        Cmd::Pdf(job) => {
            let _ = session.pdf.send(job);
        }
        // a download can be big: its own thread (like `Upload`, so it never holds one of the pool's few threads); the user interface allows
        // 4 at once. The answer is always sent, even when the thread panics.
        Cmd::SaveFile { saving, name, dir, ask, life } => {
            let (c, out) = (c.client.clone(), out.clone());
            thread::spawn(move || {
                let work = || if ask { files::download_as(&c, &saving, &name, || out.1.request_repaint()) } else { files::download(&c, &saving, &name, dir.as_deref()) };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the download stopped unexpectedly".into()));
                out.send(Evt::Saved { saving, life, result });
            });
        }
        Cmd::ChannelFiles { team, channel, name, words, page, seq } => {
            let search = !words.is_empty();
            let answer = move |channel, result| if search { Evt::FilesFound { channel, seq, result } } else { Evt::ChannelFiles { channel, page, seq, result } };
            bg(c, out, fail!(channel; |e| answer(channel, Err(e))), move |c, out| {
                let result = c.channel_files(&team, &channel, &name, page, &words).map_err(|e| e.to_string());
                out.send(answer(channel, result));
            });
        }
        Cmd::PostKinds { ids, seq } => {
            let asked = ids.clone();
            bg(c, out, fail!(asked; |e| Evt::PostKinds { seq, ids: asked, result: Err(e) }), move |c, out| {
                let result = c.posts_by_ids(&ids).map_err(|e| e.to_string());
                out.send(Evt::PostKinds { seq, ids, result });
            });
        }
        Cmd::FileText { id, life } => {
            bg(c, out, fail!(id; |e| Evt::FileText { id, life, result: Err(e) }), move |c, out| {
                let result = c.file_bytes(&id, crate::preview::TEXT_MAX).map_err(|e| e.to_string()).and_then(|b| crate::preview::text_lines(&b));
                out.send(Evt::FileText { id, life, result });
            });
        }
        Cmd::PublicLink { id, life, seq } => {
            bg(c, out, fail!(; |e| Evt::PublicLink { life, seq, result: Err(e) }), move |c, out| {
                let result = c.public_link(&id).map_err(|e| e.to_string());
                out.send(Evt::PublicLink { life, seq, result });
            });
        }
        // slow (a file can be 50 MB): its own thread, so the worker keeps serving everything else (and sign-out). The answer is always sent,
        // even when the thread panics.
        Cmd::Upload { uid, attempt, channel, path, name } => {
            let (c, out, stop) = (c.client.clone(), out.clone(), stop.clone());
            thread::spawn(move || {
                let _slot = attach::Slot; // the caller reserved it
                let work = || {
                    let (file, len) = attach::open_file(&path)?;
                    if stop.load(Ordering::Relaxed) {
                        return Err("signed out".to_string());
                    }
                    let o2 = out.clone();
                    attach::spawn_thumbnail(&name, &path, move |image| o2.send(Evt::Thumb { uid, image })); // does not hold the upload back
                    let before = attach::stamp(&file);
                    let id = c.upload(&channel, &name, &file, len).map_err(|e| e.to_string())?;
                    // it was read as it was sent: a change meanwhile means the server may have a cut or mixed file, which is not to be posted
                    if attach::stamp(&file) != before {
                        return Err("the file changed while it was uploading".into());
                    }
                    Ok(id)
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the upload stopped unexpectedly".into()));
                out.send(Evt::Uploaded { uid, attempt, result });
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// What the message box asks for, slash commands, and the buttons and dialogs of integrations.
pub(super) fn composing(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::Typing(ch, root) => {
            // best effort, and in the pool so a slow server cannot hold up real work
            bg_once(&c.busy.typing, c, out, move |c, _| {
                let _ = c.typing(&ch, &root);
            });
        }
        // in the pool, best effort: a failure just leaves the local suggestions
        Cmd::Complete { seq, kind, team, channel, prefix } => {
            // at most 2 at once; a request over that fails at once (the next pause in typing asks for the newer word)
            struct Slot(Arc<AtomicUsize>);
            impl Drop for Slot {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let slot = Slot(c.busy.completions.clone()); // given to the job, so it is released whether the job runs, is skipped or is refused
            if slot.0.fetch_add(1, Ordering::SeqCst) >= 2 {
                out.send(Evt::Completed { seq, found: None });
                return;
            }
            bg(c, out, fail!(; |_e| Evt::Completed { seq, found: None }), move |c, out| {
                let _slot = slot;
                let people = |l: Vec<Me>| l.iter().filter_map(|u| complete::person_item(&u.username, &format!("{} {}", u.first_name, u.last_name))).collect::<Vec<_>>();
                let found = match kind {
                    complete::Kind::Mention => c.autocomplete_users(&team, &channel, &prefix).map(|(a, b)| (people(a), people(b))),
                    complete::Kind::Channel => c.autocomplete_channels(&team, &prefix).map(|l| (l.iter().filter_map(|ch| complete::channel_item(&ch.name, &ch.display_name)).collect(), Vec::new())),
                    _ => Ok(Default::default()),
                };
                out.send(Evt::Completed { seq, found: found.ok() });
            });
        }
        Cmd::CommandList(team) => {
            // best effort, in the pool: without the list the built-in commands still work
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(v) = c.commands(&team) {
                    out.send(Evt::CommandList(team, commands::parse_list(&v)));
                }
            });
        }
        // user-triggered and as slow as the integration behind it: in the pool, and a refusal gives the text back like a failed send
        Cmd::Command { team, channel, root, command } => {
            bg(c, out, fail!(channel, root, command; |e| Evt::SendFailed { channel, root, msg: command, error: e, send_id: 0 }), move |c, out| match c.execute_command(&team, &channel, &root, &command) {
                Ok(v) => out.send(Evt::CommandDone(team, (channel, root), commands::trigger_of(&command).unwrap_or_default(), commands::outcome(&v))),
                Err(e) => out.send(Evt::SendFailed { channel, root, msg: command, error: e.to_string(), send_id: 0 }),
            });
        }
        // as slow as the integration behind them: in the pool
        Cmd::PostAction(click) => {
            bg(c, out, fail!(click; |e| Evt::ActionDone(click, Err(e))), move |c, out| {
                let result = c.post_action(&click).map_err(|e| e.to_string());
                out.send(Evt::ActionDone(click, result));
            });
        }
        Cmd::DialogSubmit { seq, body } => {
            bg(c, out, fail!(; |e| Evt::DialogAnswer(seq, Err(e))), move |c, out| out.send(Evt::DialogAnswer(seq, c.submit_dialog(body).map_err(|e| e.to_string()))));
        }
        Cmd::DialogLookup { seq, what } => {
            bg(c, out, fail!(; |e| Evt::DialogLookup(seq, Err(e))), move |c, out| out.send(Evt::DialogLookup(seq, c.dialog_lookup(what).map_err(|e| e.to_string()))));
        }
        Cmd::DialogExecute { seq, body } => {
            bg(c, out, fail!(; |e| Evt::DialogExecuted(seq, Err(e))), move |c, out| out.send(Evt::DialogExecuted(seq, c.execute_dialog(body).map_err(|e| e.to_string()))));
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// Custom emoji and the recently used ones.
pub(super) fn emoji(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::CustomEmoji => {
            bg_rest(c, out, fail!(; |e| Evt::CustomEmoji(Err(e))), move |c, out| out.send(Evt::CustomEmoji(c.custom_emojis().map_err(|e| e.to_string()))));
        }
        Cmd::Recent => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(l) = c.recent_emojis() {
                    out.send(Evt::Recent(l));
                }
            });
        }
        Cmd::SaveRecent(me, json) => {
            // latest wins: the newest list replaces one still waiting, and nothing is dropped (the save at exit included)
            let recent = c.busy.recent.clone();
            let first = {
                let mut r = lock(&recent);
                r.pending = Some((me, json));
                !std::mem::replace(&mut r.queued, true)
            };
            if first {
                let mut done = RecentDone(recent.clone(), true);
                bg_rest(c, out, Fail::Silent, move |c, _| loop {
                    let mut r = lock(&recent);
                    let Some((me, json)) = r.pending.take() else {
                        r.queued = false; // decided under the lock, so a save stored now starts a new job
                        done.disarm();
                        return;
                    };
                    drop(r);
                    let _ = c.save_recent_emojis(&me, &json); // a missed save only means the web app does not see it
                });
            }
        }
        Cmd::EmojiAdd { me, name, path } => {
            bg(c, out, fail!(; |e| Evt::EmojiAdded(Err((e, false)))), move |c, out| {
                let done = crate::emoji_admin::read_image(&path).map_err(|e| (e, false)).and_then(|(bytes, ext)| c.create_emoji(&me, &name, ext, &bytes).map_err(|e| (e.to_string(), crate::api::may_have_happened(e.as_ref()))));
                out.send(Evt::EmojiAdded(done));
            });
        }
        Cmd::EmojiDelete(id) => {
            let failed = id.clone();
            bg(c, out, fail!(; |e| Evt::EmojiDeleted(failed.clone(), Err((e, false)))), move |c, out| {
                let done = match c.delete_emoji(&id) {
                    Err(e) if crate::api::status(&e.to_string()) == Some(404) => Ok(()), // someone else deleted it: the row goes
                    r => r.map_err(|e| (e.to_string(), crate::api::may_have_happened(e.as_ref()))),
                };
                out.send(Evt::EmojiDeleted(id, done));
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// The channels of a team, and direct messages.
pub(super) fn channels(cmd: Cmd, c: &Session, out: &Out) -> Result<(), Box<dyn Error>> {
    match cmd {
        Cmd::SetCrt(on) => c.crt.store(on, Ordering::Relaxed), // inline: before the `Channels` sent after it
        Cmd::Channels(t) => {
            let read = std::time::Instant::now();
            out.send(Evt::Channels(t.clone(), c.channels(&t)?));
            out.send(Evt::Members(t.clone(), c.members(&t)?, read));
        }
        Cmd::Dm(id) => out.send(Evt::Dm(c.direct(&id)?)),
        Cmd::DmSearch { team, term, seq } => {
            bg(c, out, fail!(; |e| Evt::DmPeople { seq, result: Err(e) }), move |c, out| out.send(Evt::DmPeople { seq, result: c.search_people(&team, &term).map_err(|e| e.to_string()) }));
        }
        Cmd::DmOpen { ids, seq } => {
            bg(c, out, fail!(; |e| Evt::DmDone { seq, result: Err(e) }), move |c, out| {
                let result = if let [one] = ids.as_slice() { c.direct(one) } else { c.group_channel(&ids) };
                out.send(Evt::DmDone { seq, result: result.map_err(|e| e.to_string()) });
            });
        }
        Cmd::Direct(id) => {
            bg(c, out, fail!(id; |e| Evt::ProfileDmFailed { id, error: e }), move |c, out| match c.direct(&id) {
                Ok(ch) => out.send(Evt::Dm(ch)),
                Err(e) => out.send(Evt::ProfileDmFailed { id, error: e.to_string() }),
            });
        }
        Cmd::BrowseChannels { team, term, page, seq } => {
            // one request per job, in the pool (not on the worker, which keeps serving everything else); a job still queued when a newer
            // request (new filter, reopened window) arrives is skipped
            static LATEST: AtomicU64 = AtomicU64::new(0);
            LATEST.fetch_max(seq, Ordering::SeqCst); // (after a server switch the old worker may still come by with a lower number)
            bg(c, out, fail!(team, term; |e| Evt::Browse { team, term, page, seq, result: Err(e) }), move |c, out| {
                if LATEST.load(Ordering::SeqCst) != seq {
                    return;
                }
                let result = c.browse_channels(&team, &term, page).map_err(|e| e.to_string());
                out.send(Evt::Browse { team, term, page, seq, result });
            });
        }
        Cmd::ChanCounts { win, ids } => {
            // best effort: without an answer (an older server, no permission) the rows just show no count
            bg_rest(c, out, fail!(; |_e| Evt::ChanCounts { win, counts: Vec::new() }), move |c, out| {
                out.send(Evt::ChanCounts { win, counts: c.channel_counts(&ids).unwrap_or_default() });
            });
        }
        Cmd::Join { team, id } => {
            let result = c.join_channel(&id).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Join, id, result });
        }
        Cmd::CreateChannel { team, name, display, purpose, private } => {
            let result = c.create_channel(&team, &name, &display, &purpose, private).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Create, id: String::new(), result });
        }
        Cmd::Leave { team, id } => {
            let result = c.leave_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Leave, id, result });
        }
        Cmd::Archive { team, id } => {
            let result = c.archive_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Archive, id, result });
        }
        Cmd::ArchivedChannels { team, seq } => {
            bg(c, out, fail!(team; |e| Evt::Archived { team, seq, result: Err(e) }), move |c, out| {
                let result = c.archived_channels(&team).map_err(|e| e.to_string());
                out.send(Evt::Archived { team, seq, result });
            });
        }
        Cmd::Restore { team, id, win } => {
            bg(c, out, fail!(team, id; |e| Evt::Restored { team, id, win, result: Err(e) }), move |c, out| {
                let result = c.restore_channel(&id).map_err(|e| e.to_string());
                out.send(Evt::Restored { team, id, win, result });
            });
        }
        _ => unreachable!("not a command of this family"),
    }
    Ok(())
}

/// One channel: its details, members, bookmarks and my rights in it.
pub(super) fn details(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        // a file upload is slow: its own thread, like `Upload`; the rest goes to the pool. Both always answer.
        Cmd::Bookmarks { channel, req } if req.uploads() => {
            let (c, out) = (c.client.clone(), out.clone());
            thread::spawn(move || {
                let work = || bookmarks::perform(&c, &channel, req);
                let ans = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| bookmarks::Ans::Wrote(Err("the upload stopped unexpectedly".into())));
                out.send(Evt::Bookmarks { channel, ans });
            });
        }
        Cmd::Bookmarks { channel, req } => {
            let list = matches!(req, bookmarks::Req::List);
            bg(c, out, fail!(channel; |e| Evt::Bookmarks { channel, ans: bookmarks::Ans::failed(list, e) }), move |c, out| {
                let ans = bookmarks::perform(c, &channel, req);
                out.send(Evt::Bookmarks { channel, ans });
            });
        }
        Cmd::Rights { seq, user, team, channel } => {
            bg(c, out, fail!(user, channel; |e| Evt::Rights { seq, user: user.clone(), channel: channel.clone(), result: Err(e) }), move |c, out| {
                let result = history::load_rights(c, &team, &channel);
                out.send(Evt::Rights { seq, user, channel, result })
            });
        }
        // channel details: user-triggered, in the pool with their own failure events
        Cmd::Details { id, seq, pages, known } => {
            bg(c, out, fail!(id; |e| Evt::Details { id, seq, result: Err(e) }), move |c, out| {
                let result = details::load(c, &id, pages, known);
                out.send(Evt::Details { id, seq, result });
            });
        }
        Cmd::Patch { id, win, body } => {
            bg(c, out, fail!(id; |e| Evt::Patched { id, win, result: Err(e) }), move |c, out| {
                let result = c.patch_channel(&id, body).map_err(|e| e.to_string());
                out.send(Evt::Patched { id, win, result });
            });
        }
        Cmd::Privacy { id, win, private } => {
            bg(c, out, fail!(id; |e| Evt::Converted { id, win, result: Err(e) }), move |c, out| {
                let result = c.convert_channel(&id, private).map_err(|e| e.to_string());
                out.send(Evt::Converted { id, win, result });
            });
        }
        Cmd::AddMember { channel, win, user } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Add, error: Some(e) }), move |c, out| {
                let error = c.add_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Add, error });
            });
        }
        Cmd::RemoveMember { channel, win, user } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Remove, error: Some(e) }), move |c, out| {
                let error = c.remove_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Remove, error });
            });
        }
        Cmd::MemberRole { channel, win, user, admin } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Admin(admin), error: Some(e) }), move |c, out| {
                let error = c.set_channel_admin(&channel, &user.id, admin).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Admin(admin), error });
            });
        }
        Cmd::ConvertGroup { id, win, team, name, display } => {
            bg(c, out, fail!(id, team; |e| Evt::GroupConverted { id, win, team, result: Err(e) }), move |c, out| {
                let result = c.convert_group(&id, &team, &name, &display).map_err(|e| e.to_string());
                out.send(Evt::GroupConverted { id, win, team, result });
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// How my channels are listed and notify.
pub(super) fn sidebar(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        // inline too: closing and opening a conversation again must reach the server in that order
        Cmd::ConvShow { me, cat, name, show, seq } => {
            let error = c.put_preferences(&me, cat, &[(&name, if show { "true" } else { "false" })]).err().map(|e| e.to_string());
            out.send(Evt::ConvShow { name, show, seq, error });
        }
        // favorites and mute: like pins, in the pool with their own failure events
        Cmd::Favorite { me, id, on } => {
            bg(c, out, fail!(id; |e| Evt::FavoriteResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_favorite(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FavoriteResult { id, on, error });
            });
        }
        Cmd::Mute { id, on } => {
            bg(c, out, fail!(id; |e| Evt::MuteResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_muted(&id, on).err().map(|e| e.to_string());
                out.send(Evt::MuteResult { id, on, error });
            });
        }
        Cmd::NotifyProps { id, body, prev } => {
            bg(c, out, fail!(id, prev; |e| Evt::NotifyResult { id, prev, error: Some(e) }), move |c, out| {
                let error = c.set_notify_props(&id, &body).err().map(|e| e.to_string());
                out.send(Evt::NotifyResult { id, prev, error });
            });
        }
        Cmd::NotifyLoad(id) => {
            bg(c, out, fail!(id; |e| Evt::NotifyLoaded { result: Err(e), id }), move |c, out| out.send(Evt::NotifyLoaded { result: c.my_notify_props(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::Cats { me, team, life } => {
            bg(c, out, fail!(team; |e| Evt::Cats { team, life, result: Err(e) }), move |c, out| {
                let result = categories::list_request(&me, &team).and_then(|p| c.category_request("GET", &p, None).map_err(|e| e.to_string())).map(|v| categories::parse_all(&v));
                out.send(Evt::Cats { team, life, result });
            });
        }
        Cmd::CatWrite { me, team, op, life } => {
            bg(c, out, fail!(team; |e| Evt::CatDone { team, life, error: Some(e) }), move |c, out| {
                let error = op.request(&me, &team).and_then(|(m, p, b)| c.category_request(m, &p, b).map(|_| ()).map_err(|e| e.to_string())).err();
                out.send(Evt::CatDone { team, life, error });
            });
        }
        Cmd::Favs => {
            bg(c, out, fail!(; |e| Evt::Favs(Err(e))), move |c, out| out.send(Evt::Favs(c.favorite_ids().map_err(|e| e.to_string()))));
        }
        Cmd::Away(seq) => {
            bg_rest(c, out, fail!(; |_e| Evt::Away(seq, None)), move |c, out| out.send(Evt::Away(seq, c.away().ok())));
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// Teams.
pub(super) fn teams(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::TeamUnread => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(v) = c.team_unread() {
                    out.send(Evt::TeamUnread(teams::parse_unread(&v, c.crt())));
                }
            });
        }
        Cmd::TeamMuted(team) => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(list) = c.members(&team) {
                    out.send(Evt::TeamMuted(team, list.into_iter().filter(crate::api::Member::muted).map(|m| m.channel_id).collect()));
                }
            });
        }
        // on the ordered thread: the last move wins. Never `?`: a failure here says nothing about a send or a page load in flight
        Cmd::TeamsOrder { me, order } => {
            let error = c.put_preferences(&me, "teams_order", &[("", &order)]).err().map(|e| e.to_string());
            out.send(Evt::TeamsOrderSaved { order, error });
        }
        Cmd::TeamsRefresh => {
            bg(c, out, fail!(; |e| Evt::TeamsFailed(e)), move |c, out| match c.teams() {
                Ok(t) => {
                    let (order, note) = match c.teams_order() {
                        Ok(o) => {
                            out.send(Evt::TeamsOrderRead(Some(o.clone())));
                            (o, None)
                        }
                        Err(e) => {
                            out.send(Evt::TeamsOrderRead(None));
                            (String::new(), Some(format!("Could not read your team order ({e}): teams are sorted by name.")))
                        }
                    };
                    out.send(Evt::TeamsNow(teams::order(t, &order), note));
                }
                Err(e) => out.send(Evt::TeamsFailed(e.to_string())),
            });
        }
        Cmd::BrowseTeams => {
            bg(c, out, fail!(; |e| Evt::TeamBrowse(Err(e))), move |c, out| out.send(Evt::TeamBrowse(c.teams_pages().map(|p| teams::join_rows(&p)).map_err(|e| e.to_string()))));
        }
        Cmd::JoinTeam { team, user } => {
            bg(c, out, fail!(team; |e| Evt::TeamDone { act: TeamAct::Join, team, result: Err(e) }), move |c, out| {
                let result = c.join_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Join, team, result });
            });
        }
        Cmd::JoinInvite { code } => {
            bg(c, out, fail!(; |e| Evt::TeamDone { act: TeamAct::JoinInvite, team: String::new(), result: Err(e) }), move |c, out| {
                let (team, result) = match c.join_invite(&code) {
                    Ok(t) => (t, Ok(())),
                    Err(e) => (String::new(), Err(e.to_string())),
                };
                out.send(Evt::TeamDone { act: TeamAct::JoinInvite, team, result });
            });
        }
        Cmd::LeaveTeam { team, user } => {
            bg(c, out, fail!(team; |e| Evt::TeamDone { act: TeamAct::Leave, team, result: Err(e) }), move |c, out| {
                let result = c.leave_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Leave, team, result });
            });
        }
        Cmd::TeamReq { seq, team, req } => {
            bg(c, out, fail!(team, req; |e| Evt::TeamAns { seq, team, req, result: Err(e) }), move |c, out| {
                let result = crate::teamdlg::run(c, &team, &req);
                out.send(Evt::TeamAns { seq, team, req, result });
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// Other people.
pub(super) fn people(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::MemberStatuses(ids) => {
            bg_rest(c, out, Fail::Silent, move |c, out| out.send(Evt::Statuses(c.statuses(&ids))));
        }
        Cmd::CustomStatuses(ids) => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(found) = c.users_by_ids(&ids) {
                    out.send(Evt::CustomStatuses(found.into_iter().map(|u| (u.id, u.custom_status)).collect()));
                }
            });
        }
        Cmd::Statuses(ids) => {
            // best effort, in the pool: a failure must neither show an error nor cancel a real action, nor wait behind an upload
            let many = ids.len() > 1;
            let poll = move |c: &Client, out: &Out| {
                let s = c.statuses(&ids);
                if !s.is_empty() {
                    out.send(Evt::Statuses(s));
                }
            };
            // only the big poll is coalesced; a refresh of one person (profile card, details) is never dropped for another
            if many {
                bg_once(&c.busy.statuses, c, out, poll);
            } else {
                bg_rest(c, out, Fail::Silent, poll);
            }
        }
        // in the pool (one request per pause in typing must not queue behind sends and page loads); a failure just shows no people
        Cmd::Search(q) => {
            bg(c, out, fail!(q; |_e| Evt::People(q, Vec::new())), move |c, out| {
                if let Ok(users) = c.search_users(&q) {
                    out.send(Evt::People(q, users));
                }
            });
        }
        Cmd::SuggestPeople(prefix) => {
            bg(c, out, fail!(prefix; |_e| Evt::SuggestedPeople(prefix, Vec::new())), move |c, out| {
                let users = c.suggest_users(&prefix).unwrap_or_default();
                out.send(Evt::SuggestedPeople(prefix, users));
            });
        }
        // the three profile requests are in the pool and report failure by their own events: they never touch the busy flags
        Cmd::Profile(id) => {
            bg(c, out, fail!(id; |e| Evt::Profile { result: Err(e), id }), move |c, out| out.send(Evt::Profile { result: c.user(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::ProfileSeen(id) => {
            bg(c, out, Fail::Silent, move |c, out| {
                if let Ok(at) = c.last_activity(&id) {
                    out.send(Evt::ProfileSeen { id, at });
                }
            });
        }
        Cmd::MayAddTo(team) => {
            bg(c, out, fail!(team; |e| Evt::MayAddTo(team, Err(e))), move |c, out| {
                let result = crate::profile::load_may_add(c, &team);
                out.send(Evt::MayAddTo(team, result));
            });
        }
        Cmd::Users(ids) => {
            // one request for many ids; ids the server does not return (deleted users) become "(unknown)" so they are not asked again
            bg_rest(c, out, fail!(ids; |_e| Evt::NamesFailed(ids)), move |c, out| match c.users_by_ids(&ids) {
                Ok(found) => {
                    let names = ids.into_iter().map(|id| {
                        let n = found.iter().find(|u| u.id == id).map_or_else(|| "(unknown)".to_string(), |u| u.username.clone());
                        (id, n)
                    });
                    out.send(Evt::Names(names.collect()));
                    out.send(Evt::Deactivated(found.iter().filter(|u| u.delete_at > 0).map(|u| u.id.clone()).collect()));
                    // read with the name; live `user_updated` events keep it right, and a reconnect asks again (`Cmd::CustomStatuses`)
                    out.send(Evt::CustomStatuses(found.into_iter().filter(|u| u.custom_status.is_some()).map(|u| (u.id, u.custom_status)).collect()));
                }
                // A 4xx (e.g. one malformed id) fails the same way forever: give up on these ids. Anything else may be a blip: retry later.
                Err(e) if is_client_error(e.as_ref()) => out.send(Evt::Names(ids.into_iter().map(|id| (id, "(unknown)".to_string())).collect())),
                Err(_) => out.send(Evt::NamesFailed(ids)),
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// My own status, profile, security and preferences.
pub(super) fn account(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::SetStatus(me, status) => {
            // not through `?`: a refused status must not reset the busy flags of a send or a page load that is in flight
            if let Err(e) = c.set_status(&me, &status) {
                out.send(Evt::StatusFailed(e.to_string()));
            }
        }
        Cmd::SetDnd(me, end) => {
            bg(c, out, fail!(; |e| Evt::StatusFailed(e)), move |c, out| {
                if let Err(e) = c.set_dnd(&me, end) {
                    out.send(Evt::StatusFailed(e.to_string()));
                }
            });
        }
        Cmd::SetCustom(body) => {
            // the PUT is the success signal; reading me again is a bonus
            bg(c, out, fail!(body; |e| Evt::CustomDone { result: Err(e), set: Some(body) }), move |c, out| out.send(Evt::CustomDone { result: c.set_custom(Some(body.clone())).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: Some(body) }));
        }
        Cmd::ClearCustom => {
            bg(c, out, fail!(; |e| Evt::CustomDone { result: Err(e), set: None }), move |c, out| out.send(Evt::CustomDone { result: c.set_custom(None).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: None }));
        }
        Cmd::Prefs => {
            bg(c, out, fail!(; |e| Evt::Prefs(Err(e))), move |c, out| out.send(Evt::Prefs(c.preferences().map_err(|e| e.to_string()))));
        }
        Cmd::PrefsPut { me, cat, items } => {
            bg(c, out, fail!(items; |e| Evt::PrefsPut { cat, items, error: Some(e) }), move |c, out| {
                let error = c.put_preferences(&me, cat, &items.iter().map(|i| (i.name, i.value.as_str())).collect::<Vec<_>>()).err().map(|e| e.to_string());
                out.send(Evt::PrefsPut { cat, items, error });
            });
        }
        Cmd::NotifyPatch { key, value } => {
            // the server replaces the whole map of notification settings, so change one key of the fresh copy (another device may have changed the rest)
            bg(c, out, fail!(; |e| Evt::NotifyPatched(Err(e))), move |c, out| {
                let r = c.me().map_err(|e| e.to_string()).and_then(|m| serverprefs::account_body(&m, &key, &value).ok_or_else(|| "the server did not give your current notification settings".to_string())).and_then(|body| c.patch_me(body).map_err(|e| e.to_string()));
                out.send(Evt::NotifyPatched(r));
            });
        }
        // inline: before the lists that are judged by it; without an answer the old settings stay
        Cmd::MyProps => {
            if let Ok(m) = c.me() {
                out.send(Evt::UserProps(m.id.clone(), m.custom_status.clone(), Some(Box::new(m))));
            }
        }
        Cmd::Security(seq, req) => {
            let kind = std::mem::discriminant(&req);
            bg(c, out, fail!(; |e| Evt::Security(seq, crate::security::Req::failed(kind, e))), move |c, out| out.send(Evt::Security(seq, crate::security::perform(c, req))));
        }
        Cmd::PatchMe(body) => {
            bg(c, out, fail!(; |e| Evt::MyProfile(Err(e))), move |c, out| out.send(Evt::MyProfile(c.patch_me(body).map_err(|e| e.to_string()))));
        }
        Cmd::SetPicture(me, path) => {
            bg(c, out, fail!(; |e| Evt::PictureSet(Err(e))), move |c, out| {
                let done = crate::profile::read_picture(&path).and_then(|bytes| c.set_picture(&me, &bytes).map_err(|e| e.to_string()));
                out.send(Evt::PictureSet(done));
            });
        }
        _ => unreachable!("not a command of this family"),
    }
}

/// The Admin console.
pub(super) fn admin(cmd: Cmd, c: &Session, out: &Out) {
    match cmd {
        Cmd::AdminAccess => {
            bg(c, out, fail!(; |e| Evt::AdminAccess(Err(e))), move |c, out| out.send(Evt::AdminAccess(admin::load_access(c))));
        }
        Cmd::AdminUsers { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminUsers { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminUsers { seq, result: admin::fetch_users(c, req) }));
        }
        Cmd::AdminMembers { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminMembers { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminMembers { seq, result: admin::fetch_members(c, req) }));
        }
        Cmd::AdminSpaceWrite(write) => {
            let (space, id) = (write.space, write.id.clone());
            bg(c, out, fail!(id; |e| Evt::AdminSpaceWrote { space, id, result: Err(e), fresh: None }), move |c, out| {
                let (result, fresh) = admin::write_space(c, *write);
                out.send(Evt::AdminSpaceWrote { space, id, result, fresh });
            });
        }
        Cmd::AdminUserWrite(write) => {
            let id = write.id.clone();
            bg(c, out, fail!(id; |e| Evt::AdminUserWrote { id, result: Err(e), detail: None }), move |c, out| {
                let (result, detail) = admin::write_user(c, *write);
                out.send(Evt::AdminUserWrote { id, result, detail });
            });
        }
        Cmd::AdminHooks { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminHooks { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminHooks { seq, result: admin::fetch_hooks(c, req) }));
        }
        Cmd::AdminAccounts { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminAccounts { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminAccounts { seq, result: admin::fetch_accounts(c, req) }));
        }
        Cmd::AdminOauth { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminOauth { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminOauth { seq, result: admin::fetch_oauth(c, req) }));
        }
        Cmd::AdminPlugins { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminPlugins { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminPlugins { seq, result: admin::fetch_plugins(c, req) }));
        }
        Cmd::AdminConfig { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminConfig { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminConfig { seq, result: admin::fetch_config(c, req) }));
        }
        Cmd::AdminStats { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminStats { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminStats { seq, result: admin::fetch_stats(c, req) }));
        }
        Cmd::AdminReports { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminReports { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminReports { seq, result: admin::fetch_reports(c, req, &|| out.closed()) }));
        }
        Cmd::AdminSchemes { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminSchemes { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminSchemes { seq, result: admin::fetch_schemes(c, req) }));
        }
        Cmd::AdminTeams { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminTeams { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminTeams { seq, result: admin::fetch_teams(c, req) }));
        }
        Cmd::AdminChannels { seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminChannels { seq, result: Err(e) }), move |c, out| out.send(Evt::AdminChannels { seq, result: admin::fetch_channels(c, req) }));
        }
        _ => unreachable!("not a command of this family"),
    }
}
