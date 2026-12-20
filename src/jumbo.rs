// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! "Jumbo" emoji: a message made only of emoji (unicode, `:name:` of built-in or server emoji, whitespace between) is drawn large,
//! as in Mattermost's own clients.

/// At most this many emoji are drawn large; more is a normal message.
pub const MAX_JUMBO: usize = 27;
/// Longer messages are not even looked at (27 emoji with joiners fit easily), so the work is bounded.
const MAX_BYTES: usize = 512;
/// The longest unicode emoji we match, in characters (a family with skin tones is 11).
const MAX_SEQ: usize = 12;
/// Body text is 14 points; jumbo emoji are about this many times that.
pub const SCALE: f32 = 2.2;

#[derive(Debug, PartialEq)]
pub enum Piece {
    /// Ready to draw: a unicode emoji, or the glyph of a built-in `:name:`.
    Glyph(&'static str),
    /// A server emoji, by name.
    Custom(String),
}

/// The pieces of `text` when it is only emoji (1 to `MAX_JUMBO` of them), else None. `custom` says whether a server emoji exists.
pub fn is_emoji_only(text: &str, custom: impl Fn(&str) -> bool) -> Option<Vec<Piece>> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let (mut out, mut rest) = (Vec::new(), text.trim_start());
    while !rest.is_empty() {
        if out.len() == MAX_JUMBO {
            return None;
        }
        let (piece, len) = if let Some(after) = rest.strip_prefix(':') {
            let name = &after[..after.find(':').filter(|&n| n <= crate::emoji::MAX_NAME)?];
            let piece = match crate::emoji::lookup(name) {
                Some(e) => Piece::Glyph(e.glyph.as_str()),
                None if custom(name) => Piece::Custom(name.to_string()),
                None => return None,
            };
            (piece, name.len() + 2)
        } else {
            unicode_prefix(rest)?
        };
        out.push(piece);
        rest = rest[len..].trim_start();
    }
    (!out.is_empty()).then_some(out)
}

/// The longest emoji at the start of `s` and its byte length. A symbol sent without its emoji selector (`❤`) counts too.
fn unicode_prefix(s: &str) -> Option<(Piece, usize)> {
    if s.starts_with(|c: char| c.is_ascii()) && !s[1..].starts_with(['\u{FE0F}', '\u{20E3}']) {
        return None; // plain ASCII (a digit, `#`, `*`) is text unless it is a keycap
    }
    let ends: Vec<usize> = s.char_indices().skip(1).map(|(i, _)| i).take(MAX_SEQ).chain((s.chars().count() <= MAX_SEQ).then_some(s.len())).collect();
    ends.iter().rev().find_map(|&end| {
        let seq = &s[..end];
        // only the exact (fully qualified) form counts, so `©`, `™`, `↔` stay text; `❤` without its selector is the one common exception
        let e = emojis::get(seq).filter(|e| e.as_str() == seq).or_else(|| (seq == "\u{2764}").then(|| emojis::get("\u{2764}\u{FE0F}")).flatten());
        e.map(|e| (Piece::Glyph(e.as_str()), end))
    })
}

use eframe::egui;

/// Draw the pieces large, wrapping like text. A server emoji shows as its picture (still or animated) once loaded, else as `:name:`.
pub fn draw(ui: &mut egui::Ui, pieces: &[Piece], custom: &crate::custom_emoji::State, now: f64) {
    let size = egui::TextStyle::Body.resolve(ui.style()).size * SCALE;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = size * 0.15;
        for p in pieces {
            match p {
                Piece::Glyph(g) => {
                    ui.label(egui::RichText::new(*g).size(size));
                }
                Piece::Custom(name) => match custom.texture_at(name, now, ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(size, size)))) {
                    Some(t) => {
                        let (w, h) = crate::media::fit_size(t.resolution()[0] as i64, t.resolution()[1] as i64, size * 1.4, size * 1.4);
                        ui.add(egui::Image::new((t.id(), egui::vec2(w, h))));
                    }
                    None => {
                        ui.label(egui::RichText::new(format!(":{name}:")).size(size * 0.5));
                    }
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(t: &str) -> Option<usize> {
        is_emoji_only(t, |n| n == "party_parrot").map(|v| v.len())
    }

    #[test]
    fn unicode_sequences_count_as_one_each() {
        assert_eq!(count("😀"), Some(1));
        assert_eq!(count("👨‍👩‍👧‍👦"), Some(1)); // ZWJ family
        assert_eq!(count("👍🏽 👍🏿"), Some(2)); // skin tones
        assert_eq!(count("🇩🇪🇯🇵"), Some(2)); // flags
        assert_eq!(count("1️⃣"), Some(1)); // keycap
        assert_eq!(count("❤️"), Some(1)); // variation selector
        assert_eq!(count("❤"), Some(1)); // without it
        assert_eq!(count("😀\n\n 😀\t😀"), Some(3));
    }

    #[test]
    fn shortcodes_need_a_known_name() {
        assert_eq!(count(":smile: :+1:"), Some(2));
        assert_eq!(count(":party_parrot:"), Some(1));
        assert_eq!(count(":nosuchemoji:"), None);
        assert_eq!(count(":smile: :nosuchemoji:"), None);
        assert_eq!(is_emoji_only(":party_parrot:", |_| true).unwrap(), [Piece::Custom("party_parrot".into())]);
    }

    #[test]
    fn anything_else_is_not_jumbo() {
        for t in ["", "   \n", "hi", "hi 😀", "😀 hi", "😀 https://x.y", "😀`😀`", "@bob 😀", "1", "#", "*", "😀:", ":", "::", ":smile", "\u{200d}", "😀\u{200d}", "©", "®", "™", "↔", "▶", "✔", "☺", "ℹ", "2024", "1\u{FE0F}", "😀\u{FE0F}", "😀 :zzq:", ":zzq: 😀"] {
            assert_eq!(count(t), None, "{t:?}");
        }
    }

    #[test]
    fn bounded() {
        assert_eq!(count(&"😀".repeat(27)), Some(27));
        assert_eq!(count(&"😀".repeat(28)), None);
        assert_eq!(count(&"😀".repeat(10_000)), None);
        assert_eq!(count(&format!(":{}:", "a".repeat(100_000))), None);
        assert_eq!(count(&"\u{200d}".repeat(300)), None);
        assert_eq!(count(&" ".repeat(100_000)), None);
        assert_eq!(count(&"é".repeat(300)), None); // multibyte, no panic on boundaries
    }
}
