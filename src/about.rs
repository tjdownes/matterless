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

/// The lines of the notice window: what the program is, its licence, the parts it uses.
pub const NOTICES: [&str; 6] = [
    "matterless is an independent, unofficial client for Mattermost. It is not made, endorsed or supported by Mattermost, Inc.",
    "Copyright (C) 2026 TJ Downes. This program is free software under the GNU General Public License, version 3 or (at your option) any later version. It comes with ABSOLUTELY NO WARRANTY.",
    "You may copy, change and share it under the terms of that licence; the full text is in the file LICENSE of the source code (see the address below).",
    "Text uses the Inter font (SIL Open Font License 1.1). Emoji names come from iamcal/emoji-data (MIT). Video and sound are decoded by a separate helper program that uses FFmpeg (installed separately, under its own licence). YouTube videos play in the system web view through the wry library (MIT or Apache-2.0); the player itself is YouTube's, not ours.",
    "The libraries the program is built from keep their own licences (almost all MIT or Apache-2.0, all compatible with the GPL).",
    "Not affiliated with, or using, the Mattermost logo or name as its own.",
];

impl App {
    pub fn about_ui(&mut self, ui: &mut egui::Ui) {
        if !self.about {
            return;
        }
        let resp = egui::Modal::new(ui.make_persistent_id("about"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(20)))
            .show(ui.ctx(), |ui| {
                ui.set_width(460.0);
                ui.horizontal(|ui| {
                    if let Some(t) = &self.logo {
                        ui.add(egui::Image::new((t.id(), vec2(64.0, 64.0))));
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("matterless").size(24.0).strong());
                        ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(pal().muted));
                    });
                });
                ui.add_space(10.0);
                for line in NOTICES {
                    ui.label(RichText::new(line).size(12.5).color(pal().body));
                    ui.add_space(4.0);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Source code:").color(pal().muted));
                    ui.add(egui::Hyperlink::from_label_and_url(RichText::new(SOURCE_URL).color(pal().accent), SOURCE_URL));
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Esc closes this window").size(12.0).color(pal().faint));
            });
        if resp.should_close() {
            self.about = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
