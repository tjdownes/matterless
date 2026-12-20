// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Emoji names. Mattermost's own names come from the emoji-datasource list (`assets/emoji-names.tsv`, generated from iamcal/emoji-data,
//! MIT, see `assets/emoji-data-LICENSE.txt`); those are what is shown, searched and sent. The `emojis` crate adds the Unicode names
//! and the GitHub-style shortcodes (`:rofl:`) as extra spellings, so both kinds of name are understood when reading.
//! Skin-tone variants are left out (Mattermost writes them as `:+1::skin-tone-2:`, which is not supported yet).

use std::collections::HashMap;
use std::sync::OnceLock;

/// Longest emoji name we handle (the same limit as `valid_emoji_name` in api.rs).
pub const MAX_NAME: usize = 64;

const DATA: &str = include_str!("../assets/emoji-names.tsv");

/// Other spellings Mattermost accepts that are in none of the lists.
const ALIASES: [(&str, &str); 6] = [("simple_smile", "slightly_smiling_face"), ("face_palm", "facepalm"), ("man-facepalming", "man_facepalming"), ("woman-facepalming", "woman_facepalming"), ("man-shrugging", "man_shrugging"), ("woman-shrugging", "woman_shrugging")];

pub struct Emoji {
    pub glyph: String,
    /// The name to send (Mattermost's first name for it).
    pub send: String,
    /// Every spelling, Mattermost's first; lower case.
    names: Vec<String>,
    /// How many of `names` are Mattermost's own (the rest are extra spellings).
    own: usize,
}

/// `Rolling on the floor laughing` -> `rolling_on_the_floor_laughing`: lower case, words joined with `_`, punctuation dropped.
pub fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            ' ' | '-' | '_' => out.push('_'),
            c if c.is_ascii_alphanumeric() || c == '+' => out.push(c),
            _ => {}
        }
    }
    out.trim_matches('_').to_string()
}

fn key(glyph: &str) -> String {
    glyph.chars().filter(|&c| c != '\u{FE0F}').collect()
}

fn good_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= MAX_NAME && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
}

struct Table {
    all: Vec<Emoji>,
    by_name: HashMap<String, usize>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        // Mattermost's names, by glyph (variation selectors ignored)
        let mut datasource: HashMap<String, (String, Vec<String>)> = HashMap::new();
        for line in DATA.lines() {
            let Some((names, cps)) = line.split_once('\t') else { continue };
            let glyph: String = cps.split('-').filter_map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
            let names: Vec<String> = names.split(',').filter(|n| good_name(n)).map(str::to_string).collect();
            if !glyph.is_empty() && !names.is_empty() {
                datasource.insert(key(&glyph), (glyph, names));
            }
        }
        let mut all: Vec<Emoji> = Vec::new();
        for e in emojis::iter().filter(|e| e.skin_tone().is_none()) {
            let mut names = datasource.remove(&key(e.as_str())).map(|(_, n)| n).unwrap_or_default();
            let known = !names.is_empty();
            let own = names.len();
            names.extend(e.shortcodes().map(str::to_string));
            names.push(norm(e.name()));
            let mut seen = std::collections::HashSet::new();
            let mut kept = 0;
            let mut i = 0;
            names.retain(|n| {
                let keep = good_name(n) && seen.insert(n.clone());
                if keep && i < own {
                    kept += 1;
                }
                i += 1;
                keep
            });
            let own = kept;
            let send = if known { names[0].clone() } else { e.shortcode().map_or_else(|| norm(e.name()), str::to_string) };
            if good_name(&send) {
                all.push(Emoji { glyph: e.as_str().to_string(), send, names, own });
            }
        }
        // anything the list has that the crate lacks (newer versions, odd ones)
        for (_, (glyph, names)) in datasource {
            let own = names.len();
            all.push(Emoji { send: names[0].clone(), glyph, names, own });
        }
        let mut by_name: HashMap<String, usize> = HashMap::new();
        // Mattermost's first names, then its other names, then the extra spellings: an extra spelling never beats a Mattermost name
        for (i, e) in all.iter().enumerate() {
            by_name.entry(e.names[0].clone()).or_insert(i);
        }
        for (i, e) in all.iter().enumerate() {
            for n in e.names.iter().take(e.own) {
                by_name.entry(n.clone()).or_insert(i);
            }
        }
        for (i, e) in all.iter().enumerate() {
            for n in &e.names {
                by_name.entry(n.clone()).or_insert(i);
            }
        }
        Table { all, by_name }
    })
}

/// The emoji called `name` (a Mattermost name, a GitHub shortcode, a Unicode-style name or a known alias), if any.
pub fn lookup(name: &str) -> Option<&'static Emoji> {
    if name.is_empty() || name.len() > MAX_NAME {
        return None;
    }
    let t = table();
    let n = name.to_lowercase();
    let alias = ALIASES.iter().find(|(a, _)| *a == n).map(|(_, to)| *to);
    let n2 = norm(name);
    [Some(n.as_str()), alias, Some(n2.as_str())].into_iter().flatten().find_map(|k| t.by_name.get(k)).map(|&i| &t.all[i])
}

/// Emoji with a name containing `q` (any spelling), prefix matches first, at most `max`; each is listed once.
pub fn search(q: &str, max: usize) -> Vec<&'static Emoji> {
    let q = norm(q);
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, usize, usize)> = table()
        .all
        .iter()
        .enumerate()
        .filter(|(_, e)| e.own > 0) // emoji the Mattermost list lacks are readable but not offered: we would be inventing their name
        .filter_map(|(i, e)| e.names.iter().filter(|n| n.contains(&q)).map(|n| (!n.starts_with(&q), n.len(), i)).min())
        .collect();
    hits.sort_by(|a, b| (a.0, a.1, &table().all[a.2].send).cmp(&(b.0, b.1, &table().all[b.2].send)));
    hits.into_iter().take(max).map(|(_, _, i)| &table().all[i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_by_mattermost_name_github_shortcode_unicode_name_and_alias() {
        for n in ["rolling_on_the_floor_laughing", "rofl", "Rolling_On_The_Floor_Laughing", "rolling on the floor laughing"] {
            assert_eq!(lookup(n).map(|e| e.glyph.as_str()), Some("🤣"), "{n}");
        }
        assert_eq!(lookup("+1").map(|e| e.glyph.as_str()), Some("👍"));
        assert_eq!(lookup("thumbsup").map(|e| e.glyph.as_str()), Some("👍"));
        assert_eq!(lookup("face_palm").map(|e| e.glyph.as_str()), Some("🤦"));
        assert!(lookup("simple_smile").is_some());
        // names that only the Mattermost list has right
        assert_eq!(lookup("smiling_face_with_3_hearts").map(|e| e.glyph.as_str()), Some("🥰"));
        assert_eq!(lookup("star-struck").map(|e| e.glyph.as_str()), Some("🤩"));
    }

    #[test]
    fn every_name_of_the_list_finds_its_own_emoji() {
        for line in DATA.lines() {
            let (names, cps) = line.split_once('\t').unwrap();
            let glyph: String = cps.split('-').filter_map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
            for n in names.split(',') {
                assert_eq!(lookup(n).map(|e| key(&e.glyph)), Some(key(&glyph)), "{n}");
            }
        }
        assert_eq!(lookup("pencil").unwrap().glyph, "📝"); // Mattermost's alias beats the Unicode name of another emoji
        assert_eq!(lookup("pencil2").unwrap().glyph, "✏️");
        assert_eq!(lookup("sun_behind_cloud").unwrap().glyph, "🌥️");
    }

    #[test]
    fn sends_mattermosts_own_name() {
        assert_eq!(lookup("rofl").unwrap().send, "rolling_on_the_floor_laughing");
        assert_eq!(lookup("thumbsup").unwrap().send, "+1");
        assert_eq!(lookup("smile").unwrap().send, "smile");
        assert_eq!(lookup("🥰".trim()).map(|e| e.send.as_str()), None); // a glyph is not a name
        assert_eq!(lookup("smiling_face_with_three_hearts").unwrap().send, "smiling_face_with_3_hearts");
    }

    #[test]
    fn rejects_nonsense_and_oversize_names() {
        for bad in ["", "nope_not_an_emoji", "../etc", &"a".repeat(65), ":", "_"] {
            assert!(lookup(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn every_emoji_has_a_valid_name_that_finds_it_again() {
        let t = table();
        assert!(t.all.len() > 1800, "{}", t.all.len());
        for e in &t.all {
            assert!(good_name(&e.send), "{} {:?}", e.glyph, e.send);
            assert_eq!(lookup(&e.send).map(|x| x.glyph.as_str()), Some(e.glyph.as_str()), "{} {:?}", e.glyph, e.send);
        }
    }

    #[test]
    fn search_matches_every_kind_of_name_and_hides_skin_tones() {
        assert!(search("rolling on", 5).iter().any(|e| e.glyph == "🤣"));
        assert!(search("rofl", 5).iter().any(|e| e.glyph == "🤣"));
        assert!(search("", 5).is_empty());
        assert!(search("smile", 3).len() <= 3);
        assert!(search("thumbs up", 50).iter().all(|e| !e.send.contains("skin_tone")));
    }
}
