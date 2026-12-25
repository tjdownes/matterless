// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The brand image on the Customization page (spec 060, bead mtl-b37.29): shown, replaced and removed. Not a setting: it has endpoints of
//! its own (`GET`, `POST` and `DELETE /brand/image`, checked in `channels/api4/brand.go`), and changing it needs the permission `edit_brand`.
//! The requests go through the settings pages' own queue (`config_ui.rs`): one at a time, and typed settings stay as they are.
use super::config::{Ans, Req as ConfigReq};
use super::confirm::Confirm;
use super::list::uncertain;
use crate::api::Client;
use crate::{kit, media};
use eframe::egui;
use std::path::PathBuf;

pub enum Req {
    Load,
    /// Replace it with this file, checked by its reader.
    Set(PathBuf),
    Remove,
}

#[derive(Default)]
enum Shown {
    #[default]
    Unknown,
    None,
    /// Just arrived: becomes a texture when it is first drawn.
    New(egui::ColorImage),
    Drawn(egui::TextureHandle),
}

#[derive(Default)]
pub struct State {
    /// I hold `edit_brand`.
    pub may: bool,
    /// "Choose a picture" was pressed: the file picker is due.
    pub pick: bool,
    shown: Shown,
}

/// Runs on a worker thread.
pub fn run(c: &Client, req: &Req) -> Result<Ans, String> {
    match req {
        Req::Load => {
            let Some(bytes) = c.brand_image().map_err(|e| format!("The brand image could not be read: {e}"))? else { return Ok(Ans::Brand(None)) };
            let p = media::decode(&bytes, &media::PICTURE).map_err(|e| format!("The brand image could not be read: {e}"))?;
            Ok(Ans::Brand(Some(egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data))))
        }
        Req::Set(path) => {
            let bytes = crate::profile::read_picture(path)?;
            c.set_brand_image(&bytes).map_err(|e| uncertain(e.to_string()))?;
            Ok(Ans::BrandChanged("The brand image was replaced."))
        }
        Req::Remove => {
            c.raw("DELETE", "/brand/image", None).map_err(|e| uncertain(e.to_string()))?;
            Ok(Ans::BrandChanged("The brand image was removed."))
        }
    }
}

/// The question before the chosen file is sent.
pub fn ask_set(server: &str, path: PathBuf) -> (Confirm, ConfigReq) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let c = Confirm::new(server, "Replace", "the brand image", "Everyone sees this picture on the sign-in page of the web app while custom branding is on. The server moves the old one aside in its file storage; the app cannot bring it back.").button("Upload").details(vec![format!("File: {name}")]);
    (c, ConfigReq::Brand(Req::Set(path)))
}

impl State {
    pub fn loaded(&mut self, image: Option<egui::ColorImage>) {
        self.shown = image.map_or(Shown::None, Shown::New);
    }

    /// It is read again when it is next drawn.
    pub fn forget(&mut self) {
        self.shown = Shown::Unknown;
    }

    /// The section on the page. Returns the question "Remove" asks.
    pub fn section(&mut self, ui: &mut egui::Ui, server: &str, idle: bool) -> Option<(Confirm, ConfigReq)> {
        ui.label(kit::caption("Brand image (on the web app's sign-in page while custom branding is on)"));
        if let Shown::New(i) = &mut self.shown {
            self.shown = Shown::Drawn(ui.ctx().load_texture("brand-image", std::mem::take(i), egui::TextureOptions::LINEAR));
        }
        match &self.shown {
            Shown::Drawn(t) => drop(ui.add(egui::Image::new(t).max_size(egui::vec2(ui.available_width().min(400.0), 160.0)).alt_text("The brand image"))),
            Shown::None => drop(ui.label(kit::muted("None."))),
            _ => drop(ui.label(kit::muted("Not read yet."))),
        }
        if !self.may {
            return None;
        }
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            self.pick |= kit::secondary(ui, "Choose a picture...", idle);
            // (also offered for one that could not be read)
            remove = !matches!(self.shown, Shown::None) && kit::secondary(ui, "Remove brand image...", idle);
        });
        ui.label(kit::caption("PNG or JPEG, at most 10 MB. Uploaded at once after a question, not with Save changes."));
        remove.then(|| (Confirm::new(server, "Remove", "the brand image", "The sign-in page of the web app shows no picture any more.").risk("The server does not keep it: this cannot be undone."), ConfigReq::Brand(Req::Remove)))
    }

    pub fn due(&self) -> bool {
        matches!(self.shown, Shown::Unknown)
    }
}

/// Demo mode's picture.
pub fn demo() -> egui::ColorImage {
    egui::ColorImage::filled([360, 120], crate::settings::DARK.accent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_image_is_not_an_error_and_a_hostile_one_is() {
        let (c, asked) = super::super::crud::serve(vec![(404, "{}"), (200, "<html>"), (403, "{}")]);
        assert!(matches!(run(&c, &Req::Load), Ok(Ans::Brand(None))));
        assert!(run(&c, &Req::Load).is_err() && run(&c, &Req::Load).is_err());
        assert!(asked.lock().unwrap().iter().all(|a| a.starts_with("GET /brand/image")));
    }

    #[test]
    fn only_a_picture_is_uploaded() {
        let dir = std::env::temp_dir().join(format!("matterless-brand-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (text, png) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&text, "not a picture").unwrap();
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nrest").unwrap();
        let (c, asked) = super::super::crud::serve(vec![(201, r#"{"status":"OK"}"#), (200, r#"{"status":"OK"}"#)]);
        assert!(run(&c, &Req::Set(text)).is_err() && asked.lock().unwrap().is_empty());
        assert!(matches!(run(&c, &Req::Set(png)), Ok(Ans::BrandChanged(_))) && matches!(run(&c, &Req::Remove), Ok(Ans::BrandChanged(_))));
        assert_eq!(*asked.lock().unwrap(), ["POST /brand/image", "DELETE /brand/image"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
