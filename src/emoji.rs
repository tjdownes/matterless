// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Emoji names. Mattermost's own names come from the emoji-datasource list (`assets/emoji-names.tsv`, generated from iamcal/emoji-data,
//! MIT, see `assets/emoji-data-LICENSE.txt`); those are what is shown, searched and sent. The `emojis` crate adds the Unicode names
//! and the GitHub-style shortcodes (`:rofl:`) as extra spellings, so both kinds of name are understood when reading.
//! Skin-tone variants are named `<name>_<tone>_skin_tone` as on the server. They are readable by name but not listed or searched;
//! `toned` gives the variant of a listed emoji. Mixed-tone couples are not offered. Emoji newer than the server's list are not
//! offered either (it would refuse the reaction), only read.

use emojis::{EmojiVersion, SkinTone};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Longest emoji name we handle (the same limit as `valid_emoji_name` in api.rs).
pub const MAX_NAME: usize = 64;

const DATA: &str = include_str!("../assets/emoji-names.tsv");

/// Other spellings Mattermost accepts that are in none of the lists.
const ALIASES: [(&str, &str); 6] = [("simple_smile", "slightly_smiling_face"), ("face_palm", "facepalm"), ("man-facepalming", "man_facepalming"), ("woman-facepalming", "woman_facepalming"), ("man-shrugging", "man_shrugging"), ("woman-shrugging", "woman_shrugging")];

/// The newest emoji version the server knows: its `emoji_data.go` comes from emoji-datasource 6.1.1 and has none of 13.1 or later.
const SERVER_EMOJI: EmojiVersion = EmojiVersion::new(13, 0);

/// The five tones, lightest first: (name suffix on the server, the crate's tone).
const TONES: [(&str, SkinTone); 5] = [("_light_skin_tone", SkinTone::Light), ("_medium_light_skin_tone", SkinTone::MediumLight), ("_medium_skin_tone", SkinTone::Medium), ("_medium_dark_skin_tone", SkinTone::MediumDark), ("_dark_skin_tone", SkinTone::Dark)];

/// Emoji that can be toned but have no single-tone name on the server (checked against its `emoji_data.go`): not offered toned.
const NO_TONES: &str = "couple_with_heart couplekiss dancers handshake man-heart-man man-kiss-man man-wrestling man-with-bunny-ears-partying people_holding_hands woman-heart-man woman-heart-woman woman-kiss-man woman-kiss-woman woman-wrestling woman-with-bunny-ears-partying wrestlers";

pub struct Emoji {
    pub glyph: String,
    /// The name to send (Mattermost's first name for it).
    pub send: String,
    /// Every spelling, Mattermost's first; lower case.
    names: Vec<String>,
    /// How many of `names` are Mattermost's own (the rest are extra spellings).
    own: usize,
    /// Index into `GROUPS` (the picker's categories).
    pub group: usize,
    /// Where the five toned variants are in the table (itself where the server has no name for one); None: no tones.
    tones: Option<[usize; 5]>,
}

/// The picker's categories: title and a tab icon.
pub const GROUPS: [(&str, &str); 9] = [("Smileys & Emotion", "😀"), ("People & Body", "👋"), ("Animals & Nature", "🐶"), ("Food & Drink", "🍔"), ("Travel & Places", "🚗"), ("Activities", "⚽"), ("Objects", "💡"), ("Symbols", "❤️"), ("Flags", "🏁")];

fn group_index(g: emojis::Group) -> usize {
    match g {
        emojis::Group::SmileysAndEmotion => 0,
        emojis::Group::PeopleAndBody => 1,
        emojis::Group::AnimalsAndNature => 2,
        emojis::Group::FoodAndDrink => 3,
        emojis::Group::TravelAndPlaces => 4,
        emojis::Group::Activities => 5,
        emojis::Group::Objects => 6,
        emojis::Group::Symbols => 7,
        emojis::Group::Flags => 8,
    }
}

/// Every offered emoji of one category, in the standard order (skin-tone variants and emoji the Mattermost list lacks are left out).
pub fn in_group(g: usize) -> &'static [&'static Emoji] {
    static G: OnceLock<Vec<Vec<&'static Emoji>>> = OnceLock::new();
    G.get_or_init(|| {
        let mut v: Vec<Vec<&'static Emoji>> = vec![Vec::new(); GROUPS.len()];
        for e in table().all.iter().filter(|e| e.own > 0) {
            v[e.group.min(GROUPS.len() - 1)].push(e);
        }
        v
    })
    .get(g)
    .map_or(&[], Vec::as_slice)
}

/// Whether the server knows `e`, so it may be offered (lists, recently used).
pub fn offered(e: &Emoji) -> bool {
    // (a toned variant has no `own` names, to stay out of lists and search; it only exists for an emoji the server knows)
    e.own > 0 || e.send.ends_with("_skin_tone")
}

/// A name to send without its skin tone.
pub fn untoned(send: &str) -> &str {
    // (`_light_skin_tone` also ends `_medium_light_skin_tone`: the longest suffix that fits)
    TONES.iter().filter_map(|(suffix, _)| send.strip_suffix(suffix)).min_by_key(|base| base.len()).unwrap_or(send)
}

/// `e` in my skin tone (1 lightest to 5 darkest); `e` itself for 0, anything else, or an emoji without tones.
pub fn toned(e: &'static Emoji, tone: u8) -> &'static Emoji {
    let i = usize::from(tone).checked_sub(1).and_then(|t| e.tones.and_then(|v| v.get(t).copied()));
    i.map_or(e, |i| &table().all[i])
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
        let mut toneable: Vec<(usize, &'static emojis::Emoji)> = Vec::new();
        for e in emojis::iter() {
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
            let own = if e.emoji_version() > SERVER_EMOJI { 0 } else { kept };
            let send = if known { names[0].clone() } else { e.shortcode().map_or_else(|| norm(e.name()), str::to_string) };
            if good_name(&send) {
                if own > 0 && e.skin_tone().is_some() && !NO_TONES.split(' ').any(|n| n == send) {
                    toneable.push((all.len(), e));
                }
                all.push(Emoji { glyph: e.as_str().to_string(), send, names, own, group: group_index(e.group()), tones: None });
            }
        }
        // anything the list has that the crate lacks (newer versions, odd ones)
        for (_, (glyph, names)) in datasource {
            let own = names.len();
            all.push(Emoji { send: names[0].clone(), glyph, names, own, group: 7, tones: None });
        }
        for (base, e) in toneable {
            let mut at = [base; 5];
            for (slot, (suffix, tone)) in at.iter_mut().zip(TONES) {
                let Some(v) = e.with_skin_tone(tone) else { continue };
                let names: Vec<String> = all[base].names.iter().map(|n| format!("{n}{suffix}")).filter(|n| good_name(n)).collect();
                let Some(send) = names.first().cloned() else { continue }; // longer than the server takes
                let group = all[base].group;
                *slot = all.len();
                all.push(Emoji { glyph: v.as_str().to_string(), send, names, own: 0, group, tones: None });
            }
            all[base].tones = Some(at);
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
    fn every_category_has_emoji_and_nothing_is_listed_twice() {
        let mut seen = std::collections::HashSet::new();
        for (g, (title, _)) in GROUPS.iter().enumerate() {
            let list = in_group(g);
            assert!(list.len() > 20, "{title} has {}", list.len());
            for e in list {
                assert!(seen.insert(e.glyph.clone()), "{} twice", e.glyph);
                assert!(e.own > 0 && !e.glyph.is_empty());
            }
        }
        assert!(seen.len() > 1700, "{}", seen.len());
        assert!(in_group(99).is_empty());
        assert!(in_group(0).iter().any(|e| e.glyph == "🤣"));
    }

    #[test]
    fn emoji_the_server_does_not_know_are_read_but_not_offered() {
        for n in ["melting_face", "pink_heart", "heart_hands", "face_in_clouds"] {
            let e = lookup(n).unwrap_or_else(|| panic!("{n}"));
            assert!(!offered(e), "{n}");
            assert!(search(n, 50).iter().all(|x| x.glyph != e.glyph), "{n}");
            assert!(in_group(e.group).iter().all(|x| x.glyph != e.glyph), "{n}");
        }
        for n in ["smiling_face_with_tear", "ninja", "mx_claus", "+1_medium_skin_tone"] {
            assert!(offered(lookup(n).unwrap()), "{n}");
        }
        assert_eq!(lookup("women-with-bunny-ears-partying").unwrap().send, "woman-with-bunny-ears-partying"); // the server's spelling
        assert_eq!(lookup("men-with-bunny-ears-partying").unwrap().send, "man-with-bunny-ears-partying");
    }

    #[test]
    fn skin_tones_use_the_servers_names() {
        let up = lookup("+1").unwrap();
        assert_eq!((toned(up, 3).glyph.as_str(), toned(up, 3).send.as_str()), ("👍🏽", "+1_medium_skin_tone"));
        assert_eq!(lookup("thumbsup_dark_skin_tone").map(|e| e.glyph.as_str()), Some("👍🏿"));
        assert_eq!(lookup("woman_health_worker_light_skin_tone").map(|e| e.glyph.as_str()), Some("👩🏻\u{200D}⚕️"));
        for (e, t) in [(up, 0), (up, 6), (lookup("smile").unwrap(), 2), (toned(up, 1), 5)] {
            assert_eq!(toned(e, t).send, e.send);
        }
        assert_eq!(up.group, 1); // toneable emoji are listed with their category
        let hands = lookup("handshake").unwrap();
        assert_eq!(toned(hands, 2).send, "handshake"); // no name on the server
        for e in &table().all {
            for t in 1..=5 {
                let v = toned(e, t);
                assert!(good_name(&v.send), "{}", v.send);
                assert_eq!(lookup(&v.send).map(|x| x.glyph.as_str()), Some(v.glyph.as_str()), "{}", v.send);
            }
        }
    }

    /// The toned names this app sends, against the server's list (`emoji_data.go`, master of 2026-12-25): every one was in it and stood for the
    /// same emoji. The sum pins them: when it changes, compare again before writing the new one.
    #[test]
    fn the_toned_names_are_the_ones_checked_against_the_server() {
        use sha2::Digest;
        let mut names: Vec<String> = table().all.iter().filter(|e| e.send.ends_with("_skin_tone")).map(|e| format!("{} {}\n", e.send, key(&e.glyph).chars().map(|c| format!("{:x}", c as u32)).collect::<Vec<_>>().join("-"))).collect();
        names.sort();
        assert_eq!((names.len(), &sha2::Sha256::digest(names.concat())[..8]), (1405, &[70, 119, 129, 114, 230, 71, 91, 28][..]));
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
