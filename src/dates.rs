// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the app needs of jiff beyond its own calls. Times are shown and typed in `here()`: the zone chosen in my account, else this computer's.
//! shortcut: jiff notices a change of the computer's time zone after up to 5 minutes, which is fine for showing times; what turns a wall clock time
//! into a moment (reminders, scheduled messages, "clear after") asks `now` here instead.
//! shortcut: on Windows jiff reads only the name of the zone, so with "Adjust for daylight saving time automatically" switched off times are an
//! hour off in summer; read `DynamicDaylightTimeDisabled` of the system when someone needs it.

use jiff::tz::{AmbiguousOffset, TimeZone, TimeZoneDatabase};
use jiff::{Timestamp, ZonedDateTime};
use std::cell::RefCell;

// The UI runs on one thread, as for `settings::pal()`; the worker is told what it needs with the request.
thread_local! {
    static CHOSEN: RefCell<Option<TimeZone>> = const { RefCell::new(None) };
}

/// Mirrors the zone chosen in my account for the drawing code (None: this computer's), once a frame.
pub fn choose(zone: Option<&TimeZone>) {
    CHOSEN.with_borrow_mut(|c| {
        if c.as_ref() != zone {
            *c = zone.cloned();
        }
    });
}

/// The zone times are shown in.
pub fn here() -> TimeZone {
    CHOSEN.with_borrow(Clone::clone).unwrap_or_else(TimeZone::system)
}

/// Now, in `here()`; this computer's zone is the one it has at this moment (a laptop may just have landed).
pub fn now() -> ZonedDateTime {
    jiff::tz::reset_system_time_zone_cache();
    Timestamp::now().to_zoned_datetime(here())
}

/// Whose clock a typed time is read by, for the hint beside its box.
pub fn whose() -> String {
    CHOSEN.with_borrow(|c| c.as_ref().map_or_else(|| "your local time".into(), |z| format!("the time in {}", name(z).unwrap_or("UTC"))))
}

/// The name of a zone as the server takes it ("Europe/Paris"); None for one without a name (a `TZ` that is a file or a rule).
pub fn name(zone: &TimeZone) -> Option<&str> {
    zone.iana_name().filter(|_| !zone.is_unknown())
}

/// The zones to choose from: a place, or UTC. (The database also has old short names and fixed offsets.)
pub fn names() -> Vec<String> {
    const AREAS: [&str; 10] = ["Africa", "America", "Antarctica", "Arctic", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific"];
    let place = |n: &str| n == "UTC" || n.split_once('/').is_some_and(|(area, _)| AREAS.contains(&area));
    let mut names: Vec<String> = TimeZoneDatabase::bundled().available().map(|n| n.as_str().to_string()).filter(|n| place(n)).collect();
    names.sort();
    names
}

/// The time zone called `name`. Only the rules inside the app are searched: names come from the server, so they never lead to a file, and
/// they are the same on every system.
pub fn zone(name: &str) -> Option<TimeZone> {
    TimeZoneDatabase::bundled().get(name).ok().filter(|z| !z.is_unknown())
}

/// The moment or moments a clock in `zone` shows `t`; None when it jumps over it (jiff would move it).
pub fn on_clock(zone: &TimeZone, t: jiff::civil::DateTime) -> Option<jiff::tz::AmbiguousTimestamp> {
    let t = zone.to_ambiguous_timestamp(t);
    (!matches!(t.offset(), AmbiguousOffset::Gap { .. })).then_some(t)
}

/// `t` on the clock in `now`'s zone: the later one when it happens twice (a clock put back), None when the clock jumps over it.
pub fn latest(now: &ZonedDateTime, t: jiff::civil::DateTime) -> Option<ZonedDateTime> {
    let zone = now.time_zone();
    on_clock(zone, t)?.later().ok().map(|t| t.to_zoned_datetime(zone.clone()))
}

#[cfg(test)]
mod tests {
    use crate::custom_status::{Clear, DndFor, parse, set_body, until_label};
    use crate::forward::reminder_time;
    use crate::settings::{day_label, format_date_time, full_date, until_midnight};
    use serde_json::json;

    fn at(zone: &str, utc: i64) -> jiff::ZonedDateTime {
        jiff::Timestamp::from_second(utc).unwrap().to_zoned_datetime(super::zone(zone).unwrap())
    }

    /// Everything the app computes from a moment in a time zone.
    fn line(zone: &str, utc: i64) -> String {
        let t = at(zone, utc);
        let until = |c| set_body("x", "", c, &t).unwrap()["expires_at"].as_str().unwrap().to_string();
        let remind = |days: i64, time: &str| reminder_time(&format!("{} {time}", at(zone, utc + days * 86_400).date()), &t).map_or("-".into(), |r| (r - utc).to_string());
        [
            zone.to_string(),
            full_date(&t, true),
            format_date_time(&t, false, true),
            format_date_time(&t, true, false),
            until_label(utc + 1800, &t, true),
            until_label(utc + 3 * 86_400, &t, false),
            day_label(t.date(), at(zone, utc + 86_400).date()),
            day_label(t.date(), at(zone, utc + 9 * 86_400).date()),
            until(Clear::Hours4),
            until(Clear::Today),
            until(Clear::ThisWeek),
            (DndFor::Tomorrow.end(&t).unwrap() - utc).to_string(),
            until_midnight(&t).as_secs().to_string(),
            remind(0, "23:59"),
            remind(1, "01:30"),
            remind(1, "02:30"),
        ]
        .join(" | ")
    }

    /// The expected text was written by the chrono and chrono-tz version of the app (0.5.0), before it moved to jiff.
    #[test]
    fn dates_around_clock_changes_are_what_they_were_with_chrono() {
        let moments = [
            ("America/New_York", 1_804_950_000),  // the day before the clocks go forward (02:30 does not exist)
            ("America/New_York", 1_825_561_800),  // the evening before they go back
            ("America/New_York", 1_825_565_400),  // 01:30 for the first time
            ("America/New_York", 1_825_569_000),  // and for the second
            ("Europe/Paris", 1_792_881_000),      // the day of 25 hours has just begun
            ("Europe/Paris", 1_806_193_800),      // half an hour before the day of 23 hours goes forward
            ("Africa/Cairo", 1_809_000_000),      // the next midnight does not exist
            ("Africa/Cairo", 1_793_275_200),      // 23:59:59 happens twice today
            ("Australia/Lord_Howe", 1_806_763_500), // half an hour of clock change
            ("Australia/Sydney", 1_798_723_800),  // the first minutes of a year
            ("Asia/Kolkata", 1_798_723_800),
            ("Pacific/Kiritimati", 1_798_723_800),
            ("UTC", 1_798_723_800),
        ];
        let got: Vec<String> = moments.iter().map(|(z, t)| line(z, *t)).collect();
        assert_eq!(got, include_str!("dates_chrono.txt").lines().collect::<Vec<_>>());
    }

    /// Runs itself again with `TZ` naming a file, which then changes as the system's zone does on a journey.
    #[cfg(unix)]
    #[test]
    fn now_follows_a_changed_time_zone_at_once() {
        const FILE: &str = "matterless-zone-test";
        let zone = |file: &std::path::Path, name: &str| std::fs::copy(format!("/usr/share/zoneinfo/{name}"), file).unwrap();
        let hours = |t: jiff::ZonedDateTime| t.offset().seconds() / 3600;
        if let Some(file) = std::env::var_os("TZ").map(std::path::PathBuf::from).filter(|f| f.ends_with(FILE)) {
            assert_eq!(hours(super::now()), 9);
            zone(&file, "Asia/Dubai");
            assert_eq!(hours(jiff::ZonedDateTime::now()), 9, "jiff still remembers the old one: `now` is needed");
            assert_eq!(hours(super::now()), 4);
            return;
        }
        let dir = std::env::temp_dir().join(format!("matterless-zone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        zone(&dir.join(FILE), "Asia/Tokyo");
        let test = "dates::tests::now_follows_a_changed_time_zone_at_once";
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", test]).env("TZ", dir.join(FILE)).output().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn a_chosen_zone_is_used_for_every_time_until_it_is_taken_back() {
        let tokyo = super::zone("Asia/Tokyo").unwrap();
        super::choose(Some(&tokyo));
        assert_eq!((super::name(&super::here()), super::now().offset().seconds()), (Some("Asia/Tokyo"), 9 * 3600));
        assert_eq!(super::whose(), "the time in Asia/Tokyo");
        assert_eq!(crate::when(0).unwrap().to_string(), "1970-01-01T09:00:00+09:00[Asia/Tokyo]");
        super::choose(None);
        assert_eq!(super::here(), jiff::tz::TimeZone::system());
    }

    #[test]
    fn the_zones_offered_are_places_the_app_and_the_server_know() {
        let names = super::names();
        assert!(names.len() > 400 && names.iter().all(|n| super::zone(n).is_some()));
        assert!(["UTC", "Europe/Paris", "America/Argentina/Buenos_Aires"].iter().all(|n| names.iter().any(|x| x == n)));
        assert!(!names.iter().any(|n| n.starts_with("Etc/") || n == "EST5EDT"));
    }

    #[test]
    fn dates_are_read_as_they_were_with_chrono() {
        let expires = |s: &str| parse(&json!({"text": "t", "expires_at": s})).unwrap().expires;
        for (s, want) in [("2026-12-19T14:30:00Z", Some(1_797_690_600)), ("2026-12-19T14:30:00.123456789Z", Some(1_797_690_600)), ("2026-12-19T14:30:00+02:00", Some(1_797_683_400)), ("2026-12-19 14:30:00Z", Some(1_797_690_600)), ("2026-12-19T14:30:00", None), ("2026-13-19T14:30:00Z", None), ("2026-02-30T14:30:00Z", None), ("2026-12-19", None), ("", None)] {
            assert_eq!(expires(s), want, "{s}");
        }
        for (s, want) in [("2026-12-19", true), ("2028-02-29", true), ("2027-02-29", false), ("2026-1-05", false), ("2026-12-9", false), ("2026-12-190", false), ("19-12-2026", false), ("tomorrow!!", false)] {
            assert_eq!(crate::searchq::valid_date(s), want, "{s}");
        }
        let now = at("Europe/Paris", 1_798_723_800);
        for (s, want) in [("2027-1-5 9:05", Some(1_799_136_300)), (" 2027-01-05 09:05\n", Some(1_799_136_300)), ("2027-01-05 24:00", None), ("2027-01-05", None), ("2027-01-05 09:05:00", None), ("5.1.2027 09:05", None), ("2025-01-05 09:05", None)] {
            assert_eq!(reminder_time(s, &now), want, "{s}");
        }
        for (s, want) in [("Sun, 6 Nov 1994 08:49:37 +0000", Some(784_111_777_000)), ("Sun, 06 Nov 1994 08:49:37 EST", Some(784_129_777_000)), ("Mon, 06 Nov 1994 08:49:37 GMT", None), ("Friday, 25-Dec-26 08:49:37 GMT", Some(1_798_188_577_000)), ("Sunday, 06-Nov-94 08:49:37", None)] {
            assert_eq!(crate::priority::parse_http_date(s), want, "{s}");
        }
    }
}
