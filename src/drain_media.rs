// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events with pictures, animations and video, and the answers about attached files.

use super::*;

impl App {
    pub(crate) fn on_emoji_anim(&mut self, id: String, a: media::Animation) {
        let delays: Vec<u32> = a.frames.iter().map(|f| f.1).collect();
        let frames = a.frames.into_iter().enumerate().map(|(n, (p, _))| self.ctx.load_texture(format!("emoji-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR)).collect();
        self.custom.on_animation(id, frames, delays);
    }

    pub(crate) fn on_animation(&mut self, id: String, anim: Result<media::Animation, String>) {
        match anim {
            Ok(mut a) if a.frames.len() == 1 => {
                // a one-frame GIF is just a picture: no repaint timer
                let (p, _) = a.frames.remove(0);
                let t = self.ctx.load_texture(format!("file-{id}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
                self.files.insert(id, PicState::Ready(t));
            }
            Ok(a) if !a.frames.is_empty() => {
                // animated pictures are heavy (up to 32 MB of textures each): keep at most a few
                let viewing = self.viewer.as_ref().map(|f| f.id.clone());
                let mut animated: Vec<(u64, String)> = self.files.iter().filter(|(_, s)| matches!(s, PicState::Animated(_))).map(|(k, _)| (self.file_last_drawn.get(k).copied().unwrap_or(0), k.clone())).collect();
                animated.sort();
                while animated.len() >= MAX_ANIMATED {
                    let (_, k) = animated.remove(0);
                    if viewing.as_deref() != Some(k.as_str()) {
                        self.files.remove(&k);
                        self.file_last_drawn.remove(&k);
                    }
                }
                let delays = a.frames.iter().map(|f| f.1).collect();
                let frames = a
                    .frames
                    .into_iter()
                    .enumerate()
                    .map(|(n, (p, _))| self.ctx.load_texture(format!("file-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR))
                    .collect();
                self.files.insert(id, PicState::Animated(Anim { frames, delays, born: self.now }));
            }
            other => {
                // too big, odd or refused: show the server's still preview as before, and say why
                let why = other.err().unwrap_or_else(|| "no frames".into());
                self.status = format!("An animated picture could not be shown ({}), showing the still one instead.", clean_to(&why, 120));
                self.files.insert(id.clone(), PicState::Loading);
                self.cmd(Cmd::Media(Key::Picture(id)));
            }
        }
    }

    pub(crate) fn on_picture(&mut self, key: Key, picture: Option<media::Rgba>) {
        let texture = |name: String, p: media::Rgba, ctx: &egui::Context| ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
        match key {
            // a new picture that fails to load leaves the one I have
            Key::Avatar(id) if picture.is_none() && matches!(self.avatars.get(&id), Some(PicState::Ready(_))) => {}
            Key::Avatar(id) => {
                let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("avatar-{id}"), p, &self.ctx)));
                self.avatars.insert(id, state);
            }
            Key::TeamIcon(id, stamp) => {
                // an answer for an icon that has changed again since is dropped
                if self.teams.iter().any(|t| t.id == id && t.last_team_icon_update == stamp) {
                    let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("team-{id}-{stamp}"), p, &self.ctx)));
                    self.team_icons.insert(id, (stamp, state));
                }
            }
            Key::Emoji(id) if self.logged_in => {
                let t = picture.map(|p| texture(format!("emoji-{id}"), p, &self.ctx));
                self.custom.on_picture(id, t);
            }
            Key::Emoji(_) => {}
            Key::Picture(id) if matches!(self.files.get(&id), Some(PicState::Animated(_))) => {}
            Key::Picture(id) | Key::Video(id) | Key::Gif(id) => {
                let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("file-{id}"), p, &self.ctx)));
                self.files.insert(id, state);
            }
        }
    }

    pub(crate) fn on_video_bytes(&mut self, id: String, bytes: Result<Arc<Vec<u8>>, String>) {
        if let Some(p) = self.player.as_mut().filter(|p| p.file_id() == id) {
            p.on_bytes(&self.ctx, bytes);
        }
    }

    pub(crate) fn on_uploaded(&mut self, uid: u64, attempt: u32, result: Result<String, String>) {
        // a chip that was removed (or of an earlier sign-in) is not found, and an earlier try is not the current one: dropped
        if let Some(a) = self.find_att(uid).filter(|a| a.attempt == attempt) {
            a.up = match result {
                Ok(id) => {
                    attach::forget(&a.path); // a pasted picture is on the server now: the temporary file goes
                    attach::Up::Done(id)
                }
                Err(e) => attach::Up::Failed(e),
            };
        }
        // the hints of a send that had to wait are out of date once nothing waits
        if (self.status == attach::STILL || self.status == attach::FAILED_FILE) && !self.any_uploading() {
            self.status.clear();
        }
    }

    pub(crate) fn on_thumb(&mut self, uid: u64, image: media::Rgba) {
        let img = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.data);
        let ctx = self.ctx.clone();
        if let Some(a) = self.find_att(uid) {
            a.thumb = Some(ctx.load_texture(format!("att-{uid}"), img, egui::TextureOptions::LINEAR));
        }
    }
}
