// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events with pictures, animations and video, and the answers about attached files.

use super::*;

/// The waits before a picture that failed for a passing reason is asked for again; after the last it stays missing for the session.
const PICTURE_RETRY: [f64; 3] = [30.0, 120.0, 600.0];
/// At most this many pictures are remembered for another try.
/// shortcut: an entry leaves only on success or sign-out, so after this many failing pictures new ones are not retried.
const PICTURE_RETRIES_MAX: usize = 500;

impl App {
    /// Is a picture of this file (or link) still wanted? Not when its burn-on-read message burned since it was asked for (`scrub_burn`).
    fn awaits(&self, id: &str) -> bool {
        self.pics.files.contains_key(id)
    }

    pub(crate) fn on_video_length(&mut self, id: String, ms: i64) {
        if self.awaits(&id) {
            self.pics.video_len.insert(id, ms);
        }
    }

    pub(crate) fn on_emoji_anim(&mut self, id: String, a: media::Animation) {
        let delays: Vec<u32> = a.frames.iter().map(|f| f.1).collect();
        let frames = a.frames.into_iter().enumerate().map(|(n, (p, _))| self.ctx.load_texture(format!("emoji-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR)).collect();
        self.custom.on_animation(id, frames, delays);
    }

    pub(crate) fn on_animation(&mut self, id: String, anim: Result<media::Animation, String>) {
        if !self.awaits(&id) {
            return;
        }
        match anim {
            Ok(mut a) if a.frames.len() == 1 => {
                // a one-frame GIF is just a picture: no repaint timer
                let (p, _) = a.frames.remove(0);
                let t = self.ctx.load_texture(format!("file-{id}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
                self.pics.files.insert(id, PicState::Ready(t));
            }
            Ok(a) if !a.frames.is_empty() => {
                // animated pictures are heavy (up to 32 MB of textures each): keep at most a few
                let viewing = self.media.viewer.as_ref().map(|f| f.id.clone());
                let mut animated: Vec<(u64, String)> = self.pics.files.iter().filter(|(_, s)| matches!(s, PicState::Animated(_))).map(|(k, _)| (self.pics.files_drawn.get(k).copied().unwrap_or(0), k.clone())).collect();
                animated.sort();
                while animated.len() >= pics::MAX_ANIMATED {
                    let (_, k) = animated.remove(0);
                    if viewing.as_deref() != Some(k.as_str()) {
                        self.pics.files.remove(&k);
                        self.pics.files_drawn.remove(&k);
                    }
                }
                let delays = a.frames.iter().map(|f| f.1).collect();
                let frames = a
                    .frames
                    .into_iter()
                    .enumerate()
                    .map(|(n, (p, _))| self.ctx.load_texture(format!("file-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR))
                    .collect();
                self.pics.files.insert(id, PicState::Animated(Anim { frames, delays, born: self.now }));
            }
            other => {
                // too big, odd or refused: show the server's still preview as before, and say why
                let why = other.err().unwrap_or_else(|| "no frames".into());
                self.status = format!("An animated picture could not be shown ({}), showing the still one instead.", clean_to(&why, 120));
                self.pics.files.insert(id.clone(), PicState::Loading);
                self.pics.still_only.insert(id.clone()); // a retry must not download the original (and say this) again
                self.cmd(Cmd::Media(Key::Picture(id)));
            }
        }
    }

    pub(crate) fn on_picture_later(&mut self, key: Key) {
        if self.pics.retry.len() >= PICTURE_RETRIES_MAX && !self.pics.retry.contains_key(&key) {
            return;
        }
        let (tries, due) = self.pics.retry.entry(key).or_insert((0, f64::INFINITY));
        if let Some(wait) = PICTURE_RETRY.get(*tries) {
            (*tries, *due) = (*tries + 1, self.now + wait);
        }
    }

    /// Once per frame: forget the failed pictures whose wait is over, so what draws them asks again; wake up for the next one.
    pub(crate) fn picture_retry_tick(&mut self) {
        let mut next = f64::INFINITY;
        for (key, (_, due)) in &mut self.pics.retry {
            if self.now < *due {
                next = next.min(*due);
                continue;
            }
            *due = f64::INFINITY;
            match key {
                Key::Avatar(id) if matches!(self.pics.avatars.get(id), Some(PicState::Missing)) => _ = self.pics.avatars.remove(id),
                Key::TeamIcon(id, stamp) if matches!(self.pics.team_icons.get(id), Some((s, PicState::Missing)) if s == stamp) => _ = self.pics.team_icons.remove(id),
                Key::Emoji(id) => self.custom.forget_missing(id),
                Key::Picture(id) if matches!(self.pics.files.get(id), Some(PicState::Missing)) => _ = self.pics.files.remove(id),
                Key::Tile(_) | Key::Thumb(_) if matches!(self.pics.tiles.get(key), Some((PicState::Missing, _))) => _ = self.pics.tiles.remove(key),
                _ => {} // shown meanwhile, or forgotten already (videos and animations are never tried again)
            }
        }
        if next.is_finite() {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(next - self.now));
        }
    }

    pub(crate) fn on_sharp(&mut self, id: String, picture: Option<egui::ColorImage>) {
        // only for the file the viewer is still on
        let Some(f) = self.media.viewer.as_ref().filter(|f| f.id == id && self.fl.zoom.id == id) else { return };
        // nobody told the picture's size, so it is this copy's from now on: a zoomed picture stays as large as it is on the screen
        if f.width <= 0
            && let (Some(large), Some(PicState::Ready(small))) = (&picture, self.pics.files.get(&id))
        {
            self.fl.zoom.rescale(small.resolution_vec2().max_elem() / large.width().max(large.height()) as f32);
        }
        self.fl.zoom.large = Some(picture.map_or(PicState::Missing, |p| PicState::Ready(self.ctx.load_texture("viewer-large", p, egui::TextureOptions::LINEAR))));
    }

    pub(crate) fn on_picture(&mut self, key: Key, picture: Result<media::Rgba, String>) {
        if matches!(&key, Key::Picture(id) | Key::Video(id) | Key::Gif(id) if !self.awaits(id)) {
            return;
        }
        match (&picture, &key) {
            (Ok(_), _) => _ = self.pics.retry.remove(&key),
            (Err(why), Key::Picture(id)) if embeds::is_link_key(id) => embeds::note_failure(id, why), // shown on the link's card
            (Err(why), Key::Video(id)) if why == crate::video_proto::NOT_STARTED => embeds::note_failure(id, why), // shown on the file's line
            (Err(why), Key::Emoji(id)) => embeds::note_failure(&format!("emoji:{id}"), why),
            _ => {}
        }
        let picture = picture.ok();
        let texture = |name: String, p: media::Rgba, ctx: &egui::Context| ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
        match key {
            // a new picture that fails to load leaves the one I have
            Key::Avatar(id) if picture.is_none() && matches!(self.pics.avatars.get(&id), Some(PicState::Ready(_))) => {}
            Key::Avatar(id) => {
                let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("avatar-{id}"), p, &self.ctx)));
                self.pics.avatars.insert(id, state);
            }
            Key::TeamIcon(id, stamp) => {
                // an answer for an icon that has changed again since is dropped
                if self.teams.iter().any(|t| t.id == id && t.last_team_icon_update == stamp) {
                    let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("team-{id}-{stamp}"), p, &self.ctx)));
                    self.pics.team_icons.insert(id, (stamp, state));
                }
            }
            Key::Emoji(id) if self.logged_in => {
                let t = picture.map(|p| texture(format!("emoji-{id}"), p, &self.ctx));
                self.custom.on_picture(id, t);
            }
            Key::Emoji(_) => {}
            // (not asked for any more, or its message burned: dropped)
            Key::Tile(_) | Key::Thumb(_) => {
                if let Some(t) = self.pics.tiles.get_mut(&key) {
                    t.0 = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("{key:?}"), p, &self.ctx)));
                }
            }
            Key::Picture(id) if matches!(self.pics.files.get(&id), Some(PicState::Animated(_))) => {}
            Key::Picture(id) | Key::Video(id) | Key::Gif(id) => {
                let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("file-{id}"), p, &self.ctx)));
                self.pics.files.insert(id, state);
            }
        }
    }

    pub(crate) fn on_video_media(&mut self, id: String, media: Result<video::Media, String>) {
        if let Some(p) = self.media.player.as_mut().filter(|p| p.file_id() == id) {
            p.on_media(&self.ctx, media);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_failed_for_a_passing_reason_is_forgotten_after_a_wait_a_few_times() {
        let mut app = demo::app(&egui::Context::default(), "main");
        let key = Key::Picture("f".into());
        for wait in PICTURE_RETRY {
            app.pics.files.insert("f".into(), PicState::Loading);
            app.on_picture(key.clone(), Err("offline".into()));
            app.on_picture_later(key.clone());
            app.now += wait - 1.0;
            app.picture_retry_tick();
            assert!(app.pics.files.contains_key("f"), "too early");
            app.now += 1.0;
            app.picture_retry_tick();
            assert!(!app.pics.files.contains_key("f"), "asked for again when next drawn");
        }
        app.pics.files.insert("f".into(), PicState::Loading);
        app.on_picture(key.clone(), Err("offline".into()));
        app.on_picture_later(key);
        app.now += 1e6;
        app.picture_retry_tick();
        assert!(app.pics.files.contains_key("f"), "given up");
    }

    #[test]
    fn a_failed_animation_is_downloaded_once_and_only_its_still_is_tried_again() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        ctx.run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        assert!(matches!(app.pics.files[demo::CHART], PicState::Ready(_)), "the demo's picture was waited for");
        let draw = |app: &mut App| {
            app.pics.want_files.borrow_mut().push(("g".into(), Want::Gif));
            ctx.run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
            sent.try_iter().filter_map(|c| match c { Cmd::Media(k @ (Key::Gif(_) | Key::Picture(_))) if matches!(&k, Key::Gif(id) | Key::Picture(id) if id == "g") => Some(k), _ => None }).collect::<Vec<_>>()
        };
        assert!(draw(&mut app) == [Key::Gif("g".into())]);
        app.on_animation("g".into(), Err("too big".into()));
        assert!(app.status.contains("too big"));
        app.on_picture(Key::Picture("g".into()), Err(String::new()));
        app.on_picture_later(Key::Picture("g".into()));
        assert!(draw(&mut app) == [Key::Picture("g".into())], "the still, asked for by the failure");
        app.now += PICTURE_RETRY[0];
        app.picture_retry_tick();
        assert!(draw(&mut app) == [Key::Picture("g".into())], "the still again, not the original");
    }
}
