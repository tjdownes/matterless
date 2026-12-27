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

/// The server takes bigger pictures than are read back here (`media::PICTURE`).
const UNSHOWN: &str = "There is one, but it cannot be shown here: it is too large (over 8 MB or 4096 pixels a side) or not a PNG or JPEG.";

pub enum Req {
    Load,
    /// Replace it with this file, checked by its reader.
    Set(PathBuf),
    Remove,
}

#[derive(Default)]
enum Shown {
    /// Read when the page is next drawn with no error on it.
    #[default]
    Unknown,
    /// It cannot be shown, and why.
    Not(&'static str),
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
            let bytes = match c.brand_image() {
                Ok(Some(b)) => b,
                Ok(None) => return Ok(Ans::Brand(Err("None, or the server could not read it."))),
                Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::BodyExceedsLimit(_))) => return Ok(Ans::Brand(Err(UNSHOWN))),
                Err(e) => return Err(format!("The brand image could not be read: {e}")),
            };
            let shown = media::decode(&bytes, &media::PICTURE).map(|p| egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data));
            Ok(Ans::Brand(shown.map_err(|_| UNSHOWN)))
        }
        Req::Set(path) => {
            let bytes = crate::profile::read_picture(path)?;
            changed(c.set_brand_image(&bytes), "The brand image was replaced.")
        }
        Req::Remove => changed(c.raw("DELETE", "/brand/image", None).map(drop), "The brand image was removed."),
    }
}

/// A refusal is an error; without an answer nobody knows, so the picture on screen may be wrong too.
fn changed(r: Result<(), Box<dyn std::error::Error>>, done: &'static str) -> Result<Ans, String> {
    let Err(e) = r else { return Ok(Ans::BrandChanged(done)) };
    let e = e.to_string();
    let told = uncertain(e.clone());
    if told == e { Err(e) } else { Ok(Ans::BrandUnsure(format!("{told} Press Reload to see the brand image."))) }
}

/// The question before the chosen file is sent.
pub fn ask_set(server: &str, path: PathBuf) -> (Confirm, ConfigReq) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let c = Confirm::new(server, "Replace", "the brand image", "Everyone sees this picture on the sign-in page of the web app while custom branding is on. The server moves the old one aside in its file storage; the app cannot bring it back.").button("Upload").details(vec![format!("File: {name}")]);
    (c, ConfigReq::Brand(Req::Set(path)))
}

impl State {
    pub fn loaded(&mut self, image: Result<egui::ColorImage, &'static str>) {
        self.shown = image.map_or_else(Shown::Not, Shown::New);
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
            Shown::Not(why) => drop(ui.add(egui::Label::new(kit::muted(why)).wrap())),
            _ => drop(ui.label(kit::muted(if idle { "Not read: press Reload." } else { "Reading..." }))),
        }
        if !self.may {
            return None;
        }
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            self.pick |= kit::secondary(ui, "Choose a picture...", idle);
            // always offered: the server also answers "none" for one it cannot read
            remove = kit::secondary(ui, "Remove brand image...", idle);
        });
        ui.label(kit::caption("PNG or JPEG, at most 10 MB. Uploaded at once after a question, not with Save changes."));
        remove.then(|| (Confirm::new(server, "Remove", "the brand image", "The sign-in page of the web app shows no picture any more.").risk("The server does not keep it: this cannot be undone.").typed("REMOVE"), ConfigReq::Brand(Req::Remove)))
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
        assert!(matches!(run(&c, &Req::Load), Ok(Ans::Brand(Err(why))) if why.starts_with("None, or")));
        assert!(matches!(run(&c, &Req::Load), Ok(Ans::Brand(Err(UNSHOWN)))) && run(&c, &Req::Load).is_err());
        assert!(asked.lock().unwrap().iter().all(|a| a.starts_with("GET /brand/image")));
    }

    #[test]
    fn a_picture_too_large_to_show_is_not_an_error() {
        let mut png = std::io::Cursor::new(vec![]);
        image::GrayImage::new(5000, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert!(media::decode(png.get_ref(), &media::PICTURE).is_err());
        let huge: &'static str = Box::leak("x".repeat(media::PICTURE.max_bytes as usize + 1).into_boxed_str());
        let (c, _) = super::super::crud::serve(vec![(200, huge)]);
        assert!(matches!(run(&c, &Req::Load), Ok(Ans::Brand(Err(UNSHOWN)))));
    }

    #[test]
    fn a_change_without_an_answer_is_told_apart_from_a_refusal() {
        let (c, _) = super::super::crud::serve(vec![(504, "{}"), (403, "{}")]);
        assert!(matches!(run(&c, &Req::Remove), Ok(Ans::BrandUnsure(e)) if e.contains("may have been made") && e.contains("Reload")));
        assert!(run(&c, &Req::Remove).is_err_and(|e| e.starts_with("403")));
    }

    #[test]
    fn only_a_picture_is_uploaded() {
        let dir = std::env::temp_dir().join(format!("matterless-brand-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (text, png) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&text, "not a picture").unwrap();
        image::GrayImage::new(2, 2).save(&png).unwrap();
        let (c, asked) = super::super::crud::serve(vec![(201, r#"{"status":"OK"}"#), (200, r#"{"status":"OK"}"#)]);
        assert!(run(&c, &Req::Set(text)).is_err() && asked.lock().unwrap().is_empty());
        assert!(matches!(run(&c, &Req::Set(png)), Ok(Ans::BrandChanged(_))) && matches!(run(&c, &Req::Remove), Ok(Ans::BrandChanged(_))));
        assert_eq!(*asked.lock().unwrap(), ["POST /brand/image", "DELETE /brand/image"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
