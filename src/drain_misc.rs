// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events about people and small things: presence, typing, the recent emoji, name lookups, suggestions and message search.

use super::*;
use crate::proto::CompRows;

/// How long after a failed completion the same word, still at the cursor, is asked for again (seconds).
const COMP_AGAIN: f64 = 3.0;

/// Who is there, and who is typing.
#[derive(Default)]
pub struct Who {
    /// Presence of the people I have direct messages with (and anyone the server tells us about, bounded), and when I last asked.
    pub presence: HashMap<String, Presence>,
    pub presence_asked: f64,
    /// When I last chose a status myself (an answer that was already on its way must not undo it).
    pub my_status_set: Option<std::time::Instant>,
    /// Who is typing where: `typing_scope` -> (user id, time it was last seen); and where and when I last told the server I am typing.
    pub typing: HashMap<String, Vec<(String, f64)>>,
    pub typing_sent: (String, f64),
}

/// User names to ask the server for.
#[derive(Default)]
pub struct Lookups {
    pub asked: HashSet<String>,
    /// User ids to look up, sent as one request per frame.
    pub pending: Vec<String>,
    /// Do not retry name lookups before this time.
    pub blocked_until: f64,
}

impl App {
    pub(crate) fn on_recent(&mut self, l: Vec<(String, u32)>) {
        self.recent.loaded = true;
        // what I used in this session before the answer came is kept on top
        let mut merged = l;
        for (n, _) in self.recent.list.iter().rev() {
            recent::bump(&mut merged, n);
        }
        self.recent.dirty |= !self.recent.list.is_empty(); // what I used before the answer came is saved too
        self.recent.list = merged;
        self.recent.top = recent::top(&self.recent.list, 3);
    }

    pub(crate) fn on_status_failed(&mut self, e: String) {
        self.status = format!("Could not change your status: {e}");
        self.who.my_status_set = None;
        self.who.presence_asked = -1000.0; // ask now so the dot shows the real one
    }

    pub(crate) fn on_statuses(&mut self, list: Vec<(String, String, Option<i64>)>) {
        let mine_recent = self.who.my_status_set.is_some_and(|t| t.elapsed().as_secs() < 5);
        let me = self.my_id().to_string();
        self.missed.status_known |= list.iter().any(|(u, ..)| *u == me);
        let list: Vec<_> = list.into_iter().filter(|(u, _, _)| !(mine_recent && *u == me)).collect(); // an older answer must not undo my click
        let polled = list.len() > 1; // a poll answer (more than one person) is always kept; single live changes are bounded
        for (user, status, end) in list {
            if user == me {
                self.cstat.away_office = status == "ooo";
                self.cstat.dnd_until = custom_status::dnd_end_after(&status, end); // the server's word: never a stale end
            }
            if status.is_empty() {
                self.who.presence.remove(&user); // no status there: no entry, so no Do Not Disturb from before
            } else if polled || self.who.presence.len() < 2000 || self.who.presence.contains_key(&user) {
                self.who.presence.insert(user, Presence::parse(&status));
            }
        }
    }

    pub(crate) fn on_typing(&mut self, channel: String, user: String, arrived: std::time::Instant) {
        // stamped with when it arrived (not when the window got around to drawing it), and forgotten when stale
        let age = arrived.elapsed().as_secs_f64();
        if user != self.my_id() && age < TYPING_SHOWN {
            let now = self.now;
            self.who.typing.retain(|_, l| {
                l.retain(|(_, t)| now - t < TYPING_SHOWN);
                !l.is_empty()
            });
            if self.who.typing.contains_key(&channel) || self.who.typing.len() < 200 {
                if !self.names.contains_key(&user) {
                    self.lookup(&user);
                }
                let list = self.who.typing.entry(channel).or_default();
                list.retain(|(u, _)| *u != user);
                list.push((user, now - age));
                if list.len() > 20 {
                    list.remove(0); // the oldest goes, never the newest
                }
            }
        }
    }

    pub(crate) fn on_names_failed(&mut self, ids: Vec<String>) {
        for id in ids {
            self.lookups.asked.remove(&id);
        }
        self.lookups.blocked_until = self.now + 10.0;
        self.ctx.request_repaint_after(std::time::Duration::from_secs(11));
    }

    pub(crate) fn on_people(&mut self, q: String, users: Vec<Me>) {
        self.on_details_people(&q, users.clone());
        if let Some(sw) = self.switcher.as_mut().filter(|sw| sw.asked == q) {
            *sw.people = users;
        }
    }

    /// `found`: None for a failure, which is no answer: the same word is asked for again when it is typed again, or after a moment.
    pub(crate) fn on_completed(&mut self, seq: u64, found: Option<(CompRows, CompRows)>) {
        if self.comp.sent.as_ref().is_some_and(|s| s.0 == seq)
            && let Some((_, key)) = self.comp.sent.take()
        {
            match found {
                Some((first, second)) => self.comp.remote = Some(Remote { key, first, second }),
                None => self.comp.due = Some((key, self.now + COMP_AGAIN)),
            }
        }
    }

    pub(crate) fn on_suggested_people(&mut self, prefix: String, users: Vec<Me>) {
        if let Some(s) = self.find.open.as_mut() {
            s.people_busy = false;
            if s.people_asked == prefix {
                let p = prefix.to_lowercase();
                s.people = users.into_iter().filter(|u| u.username.to_lowercase().starts_with(&p)).take(6).collect();
            }
        }
    }

    pub(crate) fn on_search_results(&mut self, team: String, terms: String, all: bool, page: u32, result: Result<(Vec<Post>, bool), String>) {
        if self.find.open.as_ref().is_some_and(|s| s.asked == (team.clone(), terms.clone(), all) && s.page == page) {
            let marks = self.find.open.as_ref().map(|s| s.marks.clone()).unwrap_or_default();
            let rows = result.map(|(posts, full)| {
                let rows = posts
                    .into_iter()
                    .map(|p| {
                        let text = if priority::is_burn(&p) { String::from("Burn-on-read message") } else { pins::one_line(p.preview_text()) };
                        SearchRow {
                            channel: self.channels.iter().find(|c| c.id == p.channel_id).map(|c| clean_name(&self.label(c))),
                            at: p.create_at,
                            marks: searchq::highlight(&text, &marks),
                            text,
                            post_id: p.id,
                            bot: p.props.bot,
                            user_id: p.user_id,
                        }
                    })
                    .collect::<Vec<_>>();
                (rows, full)
            });
            if let Ok((rows, _)) = &rows {
                for id in rows.iter().map(|r| r.user_id.clone()).collect::<Vec<_>>() {
                    self.lookup(&id);
                }
            }
            if let Some(s) = self.find.open.as_mut() {
                s.loading_more = false;
                match rows {
                    Ok((rows, full)) => {
                        let mut all_rows = match s.results.take() {
                            Some(Ok(old)) if page > 0 => old,
                            _ => Vec::new(),
                        };
                        let known: HashSet<String> = all_rows.iter().map(|r| r.post_id.clone()).collect();
                        all_rows.extend(rows.into_iter().filter(|r| !known.contains(&r.post_id)));
                        all_rows.truncate(searchq::MAX_RESULTS);
                        s.more = full && all_rows.len() < searchq::MAX_RESULTS;
                        s.results = Some(Ok(all_rows));
                    }
                    Err(e) if page > 0 => {
                        s.page = page - 1; // the next click asks for this page again
                        s.note = Some(clean_to(&e, 200));
                    }
                    Err(e) => s.results = Some(Err(clean_to(&e, 200))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_completion_is_no_answer_and_the_same_word_is_asked_for_again() {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, app.channels, app.teams, app.team) = (Some(demo::me()), demo::channels().into(), demo::teams(), 0);
        app.current = Some("c-engineering".into());
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let ctx = app.ctx.clone();
        let at = |app: &mut App, now: f64, typing: bool| {
            app.now = now;
            app.comp_refresh(&ctx, typing.then(|| (complete::token_at("@al", 3).unwrap(), 3)), false);
            rx.try_iter().find_map(|c| if let Cmd::Complete { seq, .. } = c { Some(seq) } else { None })
        };
        assert_eq!(at(&mut app, 10.0, true), None, "after a pause in typing");
        let first = at(&mut app, 10.2, true).expect("asked");
        app.on_completed(first, None);
        assert!(app.comp.remote.is_none(), "a failure is not kept as an empty answer");
        assert_eq!(at(&mut app, 10.5, true), None, "not in a loop");
        // typed again: asked at once, not answered from the failure
        assert_eq!(at(&mut app, 10.6, false), None);
        assert_eq!(at(&mut app, 10.7, true), None);
        let second = at(&mut app, 10.9, true).expect("asked again");
        app.on_completed(second, None);
        assert_eq!(at(&mut app, 13.0, true), None);
        let third = at(&mut app, 14.0, true).expect("the word is still there: once more after a moment");
        app.on_completed(third, Some((vec![], vec![])));
        assert!(app.comp.remote.is_some());
        assert_eq!([at(&mut app, 20.0, true), at(&mut app, 21.0, true)], [None, None], "a real empty answer is one");
    }
}
