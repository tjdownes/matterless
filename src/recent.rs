// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Recently used reaction emoji, shared with the Mattermost web app through the `recent_emojis` preference (a JSON list of
//! `{"name": "smile", "usageCount": 3}`). The three most used show in the quick bar on a message.
//! shortcut: the preference's category and name follow the web app as remembered (category `recent_emojis`, name = my user id); if a
//! server keeps it elsewhere the list simply stays local to this session. Not checked against a live server.

use crate::api::valid_emoji_name;

/// My recently used emoji.
#[derive(Default)]
pub struct State {
    /// My recently used emoji (name, count) and the three the quick bar shows.
    pub list: Vec<(String, u32)>,
    pub top: Vec<String>,
    /// The server's list has been read (only then do we write ours: never overwrite what we have not seen), and a save is waiting.
    pub loaded: bool,
    pub dirty: bool,
    pub saved_at: f64,
}

/// What the quick bar offers until I have used enough emoji.
pub const DEFAULTS: [&str; 3] = ["+1", "grinning", "white_check_mark"];
/// At most this many are remembered.
pub const MAX: usize = 30;

/// Parse the preference value. Anything malformed is skipped; names are checked; counts are bounded.
pub fn from_json(s: &str) -> Vec<(String, u32)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(s) else { return Vec::new() };
    let mut out: Vec<(String, u32)> = Vec::new();
    for item in v.as_array().into_iter().flatten().take(200) {
        let (Some(name), count) = (item["name"].as_str(), item["usageCount"].as_u64().unwrap_or(1)) else { continue };
        if valid_emoji_name(name) && !out.iter().any(|(n, _)| n == name) {
            out.push((name.to_string(), count.clamp(1, 1_000_000) as u32));
        }
    }
    out.truncate(MAX);
    out
}

pub fn to_json(list: &[(String, u32)]) -> String {
    serde_json::Value::Array(list.iter().map(|(n, c)| serde_json::json!({"name": n, "usageCount": c})).collect()).to_string()
}

/// Count one use of `name`; the most recently used comes first among equals.
pub fn bump(list: &mut Vec<(String, u32)>, name: &str) {
    let count = list.iter().position(|(n, _)| n == name).map_or(0, |i| list.remove(i).1);
    list.insert(0, (name.to_string(), count.saturating_add(1)));
    list.truncate(MAX);
}

/// The `n` names for the quick bar: most used first (ties: most recent), padded with the defaults.
pub fn top(list: &[(String, u32)], n: usize) -> Vec<String> {
    let mut v: Vec<&(String, u32)> = list.iter().collect();
    v.sort_by_key(|(_, c)| std::cmp::Reverse(*c)); // stable: equal counts keep the recency order
    let mut out: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    // only emoji this app can draw and the server knows, and each emoji once: `+1` and `thumbsup` are the same one, and of its skin tones the
    // most used stands for all
    for name in v.into_iter().map(|(name, _)| name.as_str()).chain(DEFAULTS) {
        if out.len() >= n {
            break;
        }
        if let Some(e) = crate::emoji::lookup(name).filter(|e| crate::emoji::offered(e))
            && let base = crate::emoji::untoned(&e.send)
            && !seen.contains(&base)
        {
            seen.push(base);
            out.push(e.send.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_used_first_then_most_recent_then_defaults() {
        let mut l = Vec::new();
        assert_eq!(top(&l, 3), ["+1", "grinning", "white_check_mark"]);
        bump(&mut l, "tada");
        bump(&mut l, "heart");
        bump(&mut l, "tada");
        bump(&mut l, "some_custom_emoji_of_the_server"); // cannot be drawn: never offered
        bump(&mut l, "thumbsup");
        bump(&mut l, "+1"); // the same emoji under another name: once
        l.retain(|(n, _)| n != "thumbsup" && n != "+1" && n != "some_custom_emoji_of_the_server");
        assert_eq!(top(&l, 3), ["tada", "heart", "+1"]);
        bump(&mut l, "fire");
        assert_eq!(top(&l, 3), ["tada", "fire", "heart"]); // equal counts: the newest first
        bump(&mut l, "+1");
        assert_eq!(top(&l, 2), ["tada", "+1"]);
        assert_eq!(top(&l, 0), Vec::<String>::new());
    }

    #[test]
    fn unknown_and_duplicate_emoji_are_not_offered() {
        let l = vec![("some_custom_emoji".to_string(), 9), ("thumbsup".to_string(), 5), ("+1".to_string(), 4), ("tada".to_string(), 1), ("melting_face".to_string(), 8)];
        assert_eq!(top(&l, 3), ["+1", "tada", "grinning"]);
        assert_eq!(top(&[("+1_dark_skin_tone".to_string(), 2)], 1), ["+1_dark_skin_tone"]); // a toned one is offered
        let l = [("tada", 1), ("+1", 3), ("+1_dark_skin_tone", 5), ("wave_light_skin_tone", 2), ("wave_medium_light_skin_tone", 2)].map(|(n, c)| (n.to_string(), c));
        assert_eq!(top(&l, 3), ["+1_dark_skin_tone", "wave_light_skin_tone", "tada"], "one tone of each");
    }

    #[test]
    fn the_list_stays_bounded_and_unique() {
        let mut l = Vec::new();
        for i in 0..100 {
            bump(&mut l, &format!("e{i}"));
            bump(&mut l, "same");
        }
        assert!(l.len() <= MAX);
        assert_eq!(l.iter().filter(|(n, _)| n == "same").count(), 1);
        assert_eq!(l[0].0, "same");
    }

    #[test]
    fn json_round_trips_and_junk_is_skipped() {
        let l = vec![("smile".to_string(), 3), ("+1".to_string(), 1)];
        assert_eq!(from_json(&to_json(&l)), l);
        assert!(from_json("not json").is_empty());
        assert!(from_json("{}").is_empty());
        let r = from_json(r#"[{"name":"smile","usageCount":2},{"name":"../x"},{"name":5},{"name":"smile"},{"usageCount":9},{"name":"ok","usageCount":99999999999}]"#);
        assert_eq!(r, vec![("smile".to_string(), 2), ("ok".to_string(), 1_000_000)]);
    }
}
