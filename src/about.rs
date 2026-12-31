// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The logo in the app (window icon, login screen) and the About window with the legal notices (spec 027).

use super::*;

/// The app icon, 256 px, built into the program.
const ICON_PNG: &[u8] = include_bytes!("../assets/logo/app-icon-256.png");

/// Where the source code is, as the GPL asks to be told.
const SOURCE_URL: &str = "https://github.com/tjdownes/matterless";

fn decode_icon() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

/// The window (and, on a Mac, Dock) icon. None if the built-in picture cannot be read: the window then keeps the default icon.
pub fn window_icon() -> Option<egui::IconData> {
    decode_icon().map(|(rgba, width, height)| egui::IconData { rgba, width, height })
}

pub fn logo_image() -> Option<egui::ColorImage> {
    decode_icon().map(|(rgba, w, h)| egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba))
}

/// THIRD-PARTY-NOTICES.md (every library and bundled file, made by tools/third-party-notices.sh), then THIRD-PARTY-FFMPEG.md (the native
/// libraries of the macOS app, made by tools/ffmpeg-notices.sh), packed by build.rs.
const THIRD_PARTY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notices.deflate"));

/// Both notice files, unpacked and split once, when the viewer opens; it draws only the visible lines, so the size costs nothing per frame.
fn third_party_lines() -> &'static [String] {
    static LINES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LINES.get_or_init(|| String::from_utf8_lossy(&miniz_oxide::inflate::decompress_to_vec(THIRD_PARTY).unwrap_or_default()).lines().map(String::from).collect())
}

/// The lines of the notice window: what the program is, its licence, the parts it uses.
pub const NOTICES: [&str; 6] = [
    "matterless is an independent, unofficial client for Mattermost. It is not made, endorsed or supported by Mattermost, Inc.",
    "Copyright (C) 2026 TJ Downes. This program is free software under the GNU General Public License, version 3 or (at your option) any later version. It comes with ABSOLUTELY NO WARRANTY.",
    "You may copy, change and share it under the terms of that licence; the full text is in the file LICENSE of the source code (see the address below).",
    "Text uses the Inter font (SIL Open Font License 1.1). Emoji names come from iamcal/emoji-data (MIT). Video and sound are decoded by a separate helper program that uses FFmpeg. The macOS app bundles Homebrew's FFmpeg libraries (a GPL-3.0-or-later build, with x264 and x265); their notices are below and the written source offer is SOURCE-OFFER.md in the app and on the release page. YouTube videos play in the system web view through the wry library (MIT or Apache-2.0); the player itself is YouTube's, not ours.",
    "The libraries the program is built from keep their own licences (almost all MIT or Apache-2.0); see Third-party licences below.",
    "Not affiliated with, or using, the Mattermost logo or name as its own.",
];

impl App {
    pub fn about_ui(&mut self, ui: &mut egui::Ui) {
        if !self.about {
            return;
        }
        let view_id = ui.make_persistent_id("about_licences");
        let viewing = ui.data(|d| d.get_temp::<bool>(view_id)).unwrap_or(false);
        let sub = format!("Version {}", env!("CARGO_PKG_VERSION"));
        let mut check = false;
        let out = if viewing {
            let lines = third_party_lines();
            let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
            crate::dialog::Dialog::new("about", "Third-party licences").subtitle("The same text is in THIRD-PARTY-NOTICES.md and THIRD-PARTY-FFMPEG.md").size(crate::dialog::Size::Large).actions().show(ui, |ui, dlg| {
                dlg.body(ui, |ui, area| {
                    egui::ScrollArea::vertical().max_height(area.y).auto_shrink([false, false]).show_rows(ui, row_h, lines.len(), |ui, range| {
                        for l in &lines[range] {
                            // one row per line keeps the rows equally high; a very long line is cut (the file has it whole)
                            ui.add(egui::Label::new(RichText::new(l).monospace().size(11.5).color(pal().body)).truncate());
                        }
                    });
                });
                dlg.footer(ui, |ui| {
                    if crate::kit::secondary(ui, "Back", true) {
                        ui.data_mut(|d| d.insert_temp(view_id, false));
                    }
                });
            })
        } else {
            crate::dialog::Dialog::new("about", "matterless").subtitle(&sub).size(crate::dialog::Size::Medium).show(ui, |ui, dlg| dlg.body(ui, |ui, _| {
                // what it is beside the logo, the legal text small, then the two things that can be done here
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = crate::kit::sp::S3;
                    if let Some(t) = &self.logo {
                        ui.add(egui::Image::new((t.id(), vec2(64.0, 64.0))));
                    }
                    ui.add(egui::Label::new(RichText::new(NOTICES[0]).color(pal().text)).wrap());
                });
                for line in &NOTICES[1..] {
                    ui.label(crate::kit::caption(line));
                }
                crate::kit::section_header(ui, "Source and licences");
                ui.horizontal(|ui| {
                    ui.label(crate::kit::caption("Source code"));
                    ui.add(egui::Hyperlink::from_label_and_url(RichText::new(SOURCE_URL).color(pal().accent), SOURCE_URL));
                });
                if ui.link(RichText::new("Third-party licences").color(pal().accent)).clicked() {
                    ui.data_mut(|d| d.insert_temp(view_id, true));
                }
                check = self.about_update_ui(ui);
            }))
        };
        if check {
            self.start_update_check();
        }
        if out.close {
            if viewing {
                ui.data_mut(|d| d.insert_temp(view_id, false)); // Esc leaves the licence view first
            } else {
                self.about = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THIRD_PARTY: &str = include_str!("../THIRD-PARTY-NOTICES.md");
    const THIRD_PARTY_NATIVE: &str = include_str!("../THIRD-PARTY-FFMPEG.md");

    #[test]
    fn the_built_in_icon_decodes_to_a_square() {
        let i = window_icon().expect("icon");
        assert_eq!((i.width, i.height), (256, 256));
        assert_eq!(i.rgba.len(), 256 * 256 * 4);
        assert!(logo_image().is_some());
    }

    #[test]
    fn the_notices_carry_the_gpl_statements() {
        let all = NOTICES.join(" ");
        for needle in ["GNU General Public License", "ABSOLUTELY NO WARRANTY", "Copyright (C) 2026 TJ Downes", "not made, endorsed"] {
            assert!(all.contains(needle), "{needle}");
        }
        assert!(SOURCE_URL.starts_with("https://"));
    }

    #[test]
    fn the_native_library_notices_and_offer_are_shown() {
        assert!(THIRD_PARTY_NATIVE.contains("Bundled native libraries (macOS app)") && THIRD_PARTY_NATIVE.contains("SOURCE-OFFER.md"));
        assert!(NOTICES.join(" ").contains("SOURCE-OFFER.md"));
        // every package in the table's first column must have its licence section, so a stale file fails
        let table = THIRD_PARTY_NATIVE.lines().skip_while(|l| !l.starts_with("| Package")).skip(2).take_while(|l| l.starts_with('|'));
        let names: Vec<&str> = table.filter_map(|l| l.split('|').nth(1)).map(str::trim).collect();
        assert!(names.len() >= 10);
        for n in names {
            assert!(THIRD_PARTY_NATIVE.contains(&format!("Used by: {n} (")) || THIRD_PARTY_NATIVE.contains(&format!(", {n} (")), "no licence text for {n}: run tools/ffmpeg-notices.sh");
        }
    }

    /// Every crate in Cargo.lock that is not ours (it has a `source`) must be named in the notices, so a new dependency cannot slip in
    /// unnoticed: run tools/third-party-notices.sh to fix a failure.
    #[test]
    fn the_third_party_notices_name_every_locked_crate() {
        let lock = include_str!("../Cargo.lock");
        let mut n = 0;
        for block in lock.split("[[package]]").skip(1) {
            if !block.lines().any(|l| l.starts_with("source = ")) {
                continue;
            }
            let field = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim_matches('"')).unwrap_or_else(|| panic!("no {k} in {block}"));
            let (name, version) = (field("name = "), field("version = "));
            n += 1;
            assert!(THIRD_PARTY.contains(&format!("| {name} | {version} |")), "THIRD-PARTY-NOTICES.md lacks {name} {version}: run tools/third-party-notices.sh");
        }
        assert!(THIRD_PARTY.contains("## Rust standard library (Rust "), "the standard library is linked but not in Cargo.lock");
        assert!(n > 100, "Cargo.lock parsing found only {n} crates");
        assert!(THIRD_PARTY.len() < 2_000_000);
    }

    #[test]
    fn the_viewer_unpacks_both_notice_files() {
        assert!(third_party_lines().iter().eq(THIRD_PARTY.lines().chain(THIRD_PARTY_NATIVE.lines())));
    }
}
