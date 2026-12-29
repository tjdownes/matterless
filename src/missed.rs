// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What arrived while the connection was down: the counts from before that the lists read after it are compared with, what was found, and the
//! one text that tells it. When that happens, and by which rules a channel counts, is `notifprefs`; replies in followed threads are compared
//! in `threads`.

use super::{Post, UnreadCounts};
use std::collections::{HashSet, VecDeque};
use std::time::Instant;

/// The summary waits this long (seconds) for all its answers; a slower one gets a summary of its own.
pub const MISSED_WAIT: f64 = 5.0;
/// While something waits for my status, it is asked for this often (seconds).
pub const STATUS_AGAIN: f64 = 10.0;
/// Messages held back meanwhile; the oldest go first.
pub const HELD_MAX: usize = 50;

/// The counts of one list: of the open team's channels, or of my channels in all teams.
#[derive(Default)]
pub struct Baseline {
    /// Those when the connection dropped, with what was told since.
    pub at_drop: Option<UnreadCounts>,
    /// From the reconnect until the list has been read again: when that was, and the counts from before.
    pub waiting: Option<(f64, UnreadCounts)>,
}

impl Baseline {
    /// The connection is back. Counts of an earlier drop that no list was compared with yet are the ones to go by.
    fn back(&mut self, now: f64) {
        if let Some(dropped) = self.at_drop.take() {
            self.waiting = Some((now, self.waiting.take().map_or(dropped, |w| w.1)));
        }
    }

    /// A live message was counted, so it is not one that was missed: the counts from before take it too.
    pub fn counted_live(&mut self, channel: &str, total: i64, mentions: i64) {
        for counts in self.at_drop.iter_mut().chain(self.waiting.iter_mut().map(|w| &mut w.1)) {
            if let Some(c) = counts.get_mut(channel) {
                *c = (c.0 + total, c.1 + mentions);
            }
        }
    }

    /// The list was compared with `before`, and `known` is what it said of the channels nothing was told about. `old`: it was asked for
    /// before the last reconnect, so the next one is compared too. (And if it dropped again meanwhile, the next summary goes on from here.)
    pub fn compared(&mut self, now: f64, mut before: UnreadCounts, known: UnreadCounts, old: bool) {
        if old {
            before.extend(known.clone());
            self.waiting = Some((now.next_up(), before));
        }
        if let Some(counts) = &mut self.at_drop {
            counts.extend(known);
        }
    }
}

/// Everything about the last drop and reconnect.
#[derive(Default)]
pub struct Missed {
    pub here: Baseline,
    pub away: Baseline,
    /// The last reconnect: lists of the open team read before it, and lists of all my channels with a lower number, may not have what came
    /// just before it.
    pub back_at: Option<Instant>,
    pub away_from: u64,
    /// What was found, for one summary, and when that is shown at the latest.
    pub found: Vec<Found>,
    pub tell_by: Option<f64>,
    /// My status was heard since the connection came back: Do Not Disturb may have been switched on meanwhile.
    pub status_known: bool,
    /// Messages that wait for it, and when it was last asked for.
    pub held: VecDeque<(Post, String)>,
    pub status_asked: f64,
}

impl Missed {
    /// A reconnect. `away_from`: the number of the next list of all my channels.
    pub fn back(&mut self, now: f64, away_from: u64) {
        (self.tell_by, self.status_known) = (Some(now + MISSED_WAIT), false);
        (self.back_at, self.away_from) = (Some(Instant::now()), away_from);
        self.here.back(now);
        self.away.back(now);
        self.away.waiting.take_if(|w| w.1.is_empty()); // (one team: no list to wait for)
    }

    /// Another team opens: the open one's counts are not to be compared with its list. Those of all teams still are.
    pub fn team_left(&mut self) {
        (self.here, self.away.at_drop) = (Baseline::default(), None);
    }
}

/// Messages that arrived in a channel, or replies in a thread (`root`), while I was offline.
pub struct Found {
    pub n: i64,
    pub channel: String,
    pub root: String,
    pub place: String,
}

/// One text for all of it, and what a click opens: the channel with the most messages, or without any the thread with the most replies.
pub fn missed_text(mut found: Vec<Found>) -> Option<(String, Found)> {
    found.sort_by_key(|m| (!m.root.is_empty(), std::cmp::Reverse(m.n)));
    let part = |replies: bool, one: &str, many: &str| {
        let (mut total, mut places, mut seen) = (0i64, Vec::new(), HashSet::new());
        for m in found.iter().filter(|m| m.root.is_empty() != replies) {
            total = total.saturating_add(m.n);
            if seen.insert(m.place.as_str()) && places.len() < 3 {
                places.push(m.place.as_str());
            }
        }
        let more = seen.len() - places.len();
        let more = if more > 0 { format!(", {more} more") } else { String::new() };
        (total > 0).then(|| format!("{total} new {} {}{more}", if total == 1 { one } else { many }, places.join(", ")))
    };
    let parts: Vec<String> = [part(false, "message in", "messages in"), part(true, "reply to threads you follow in", "replies to threads you follow in")].into_iter().flatten().collect();
    let body = parts.join("; ");
    (!found.is_empty()).then(|| (body, found.swap_remove(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(n: i64) -> UnreadCounts {
        [("c".to_string(), (n, 0))].into()
    }

    #[test]
    fn the_counts_of_the_first_drop_are_compared_until_a_list_was() {
        let mut m = Missed::default();
        m.here.at_drop = Some(counts(1));
        m.away.at_drop = Some(UnreadCounts::new());
        m.back(10.0, 3);
        assert_eq!((m.here.waiting.clone(), m.away.waiting.is_none(), m.tell_by, m.away_from), (Some((10.0, counts(1))), true, Some(10.0 + MISSED_WAIT), 3));
        // it drops again before a list came: the older counts stay, and a live message counts in both
        m.here.at_drop = Some(counts(5));
        m.here.counted_live("c", 1, 1);
        assert_eq!(m.here.at_drop, Some([("c".to_string(), (6, 1))].into()));
        m.back(20.0, 4);
        assert_eq!(m.here.waiting, Some((20.0, [("c".to_string(), (2, 1))].into())));
    }

    #[test]
    fn a_list_from_before_the_reconnect_is_compared_again() {
        let mut b = Baseline { at_drop: Some(counts(1)), waiting: None };
        b.compared(10.0, counts(1), counts(4), false);
        assert_eq!((b.at_drop.clone(), b.waiting.is_none()), (Some(counts(4)), true));
        b.compared(10.0, counts(1), counts(7), true);
        assert_eq!((b.at_drop, b.waiting), (Some(counts(7)), Some((10.0_f64.next_up(), counts(7)))));
    }

    #[test]
    fn another_team_keeps_only_what_waits_for_the_list_of_all() {
        let waiting = || Baseline { at_drop: Some(counts(1)), waiting: Some((1.0, counts(2))) };
        let mut m = Missed { here: waiting(), away: waiting(), ..Default::default() };
        m.team_left();
        assert_eq!((m.here.at_drop, m.here.waiting, m.away.at_drop, m.away.waiting), (None, None, None, Some((1.0, counts(2)))));
    }

    /// The summary after a long time offline, with messages in every channel (`tell_missed`).
    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_missed_text() {
        for n in [500usize, 3500, 8500] {
            let found = || (0..n).map(|k| Found { n: 3, channel: format!("c{k}"), root: String::new(), place: format!("Channel number {k}") }).collect::<Vec<_>>();
            let ms = (0..9).map(|_| { let f = found(); let t0 = std::time::Instant::now(); std::hint::black_box(missed_text(f)); t0.elapsed().as_secs_f64() * 1e3 }).collect();
            println!("missed summary of {n} channels: {:.2} ms", crate::perfbench::median(ms));
        }
    }

    #[test]
    fn the_summary_names_three_places_and_how_many_more() {
        let m = |n: i64, place: &str, root: &str| Found { n, channel: place.into(), root: root.into(), place: place.into() };
        assert!(missed_text(vec![]).is_none());
        let (text, first) = missed_text(vec![m(9, "T", "r"), m(1, "A", ""), m(3, "B", "")]).unwrap();
        assert_eq!((text.as_str(), first.channel.as_str()), ("4 new messages in B, A; 9 new replies to threads you follow in T", "B"));
        let (text, first) = missed_text(vec![m(1, "T", "r")]).unwrap();
        assert_eq!((text.as_str(), first.root.as_str()), ("1 new reply to threads you follow in T", "r"));
        assert_eq!(missed_text((0..5).map(|i| m(5 - i, &format!("c{i}"), "")).collect()).unwrap().0, "15 new messages in c0, c1, c2, 2 more");
        // two channels of the same name are one place
        assert_eq!(missed_text(["a", "a", "b", "c", "d", "d"].map(|p| m(1, p, "")).into()).unwrap().0, "6 new messages in a, b, c, 1 more");
    }
}
