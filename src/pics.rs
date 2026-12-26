// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The pictures held as textures (avatars, team icons, attached pictures, video posters): how each stands, and which are dropped.

use super::*;

/// Which of the decoded pictures to drop: only `Ready` ones count against `max` (a picture that is loading or failed costs nothing and
/// is kept, so it is never requested again and again), the least recently drawn go first, and nothing drawn in the last few frames or
/// being viewed is dropped (otherwise a screen with more pictures than the limit would refetch them in a loop).
pub fn pictures_to_evict(ready: &[(String, u64)], max: usize, frame: u64, viewing: Option<&str>) -> Vec<String> {
    if ready.len() <= max {
        return vec![];
    }
    let mut candidates: Vec<&(String, u64)> = ready.iter().filter(|(id, last)| Some(id.as_str()) != viewing && last + 3 < frame).collect();
    candidates.sort_by_key(|(_, last)| *last);
    candidates.into_iter().take(ready.len() - max).map(|(id, _)| id.clone()).collect()
}

/// Animated pictures kept decoded at once (each can hold up to 32 MB of textures).
pub const MAX_ANIMATED: usize = 4;

/// Avatars decoded at once, and most new avatar requests in one frame.
pub const MAX_AVATARS: usize = 300;
pub const NEW_AVATARS: usize = 20;
/// Attached pictures kept as textures (about 4 MB each at most).
pub const MAX_PICTURES: usize = 16;
/// Video posters kept as textures, apart from the pictures (at most 1.6 MB each): a dropped one costs a download of up to 16 MB.
pub const MAX_POSTERS: usize = 64;
/// Webhook pictures kept as textures, apart from the attached ones: decoded at 96 px (36 KB each, about 9 MB in all).
pub const MAX_ICONS: usize = 256;

/// What to fetch for a file that is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    Picture,
    Video,
    Gif,
}

/// A decoded animation: one texture per frame, how long each shows, and when it started (egui time) so it plays in a loop.
pub struct Anim {
    pub frames: Vec<egui::TextureHandle>,
    pub delays: Vec<u32>,
    pub born: f64,
}

impl Anim {
    /// The frame to show at `now` and when to draw again (None in reduced-motion mode: the first frame, no timer).
    pub fn at(&self, now: f64) -> (&egui::TextureHandle, Option<std::time::Duration>) {
        if settings::still() {
            return (&self.frames[0], None);
        }
        let (i, wait) = media::frame_at(&self.delays, now - self.born);
        (&self.frames[i.min(self.frames.len() - 1)], Some(std::time::Duration::from_secs_f64(wait.clamp(0.01, 10.0))))
    }
}

/// Where a picture stands (avatars: initials are drawn until, and unless, it is `Ready`).
pub enum PicState {
    Loading,
    Ready(egui::TextureHandle),
    Animated(Anim),
    Missing,
}

/// The pictures held, and what this frame asks for.
#[derive(Default)]
pub struct Pics {
    pub avatars: HashMap<String, PicState>,
    /// Team icons by team id: the `last_team_icon_update` each was asked for, and its picture. One entry per team (an old stamp is replaced).
    pub team_icons: HashMap<String, (i64, PicState)>,
    /// Attached pictures by file id; at most `MAX_PICTURES` kept (posters: `MAX_POSTERS`, webhook pictures: `MAX_ICONS`), least recently drawn dropped first.
    pub files: HashMap<String, PicState>,
    /// Pictures that failed for a passing reason: tries so far and when the next is due (`drain_media.rs`).
    pub retry: HashMap<Key, (usize, f64)>,
    /// GIFs whose animation failed: from then on only their still preview is asked for.
    pub still_only: std::collections::HashSet<String>,
    pub files_drawn: HashMap<String, u64>,
    /// Frame each sidebar avatar was last drawn at (for dropping the least recent textures).
    pub avatars_drawn: std::cell::RefCell<HashMap<String, u64>>,
    pub want_avatars: std::cell::RefCell<Vec<String>>,
    pub want_files: std::cell::RefCell<Vec<(String, Want)>>,
    pub seen_files: std::cell::RefCell<Vec<String>>,
    pub video_len: HashMap<String, i64>,
    pub video_ok: bool,
    pub preview_ok: std::cell::RefCell<HashSet<String>>,
}

impl App {
    /// Keep at most MAX_AVATARS decoded avatars: the sidebar's least recently drawn go first (see `pictures_to_evict`; pictures only the
    /// message list draws carry no stamp and count as drawn now).
    pub fn evict_avatars(&mut self) {
        let drawn = self.pics.avatars_drawn.borrow();
        let ready: Vec<(String, u64)> = self.pics.avatars.iter().filter(|(_, st)| matches!(st, PicState::Ready(_))).map(|(id, _)| (id.clone(), drawn.get(id).copied().unwrap_or(self.frame))).collect();
        let drop_ids = pictures_to_evict(&ready, MAX_AVATARS, self.frame, Some(self.my_id()));
        drop(drawn);
        for id in drop_ids {
            self.pics.avatars.remove(&id);
            self.pics.avatars_drawn.borrow_mut().remove(&id);
        }
    }

    /// Ask once for the icon of each team that has one (`last_team_icon_update` > 0), and again when it changes; forget the pictures of
    /// teams that are gone. One entry per team, so the cache is as small as the list of teams.
    pub fn ask_team_icons(&mut self) {
        let ask = teams::icons_to_ask(&self.teams, |id| self.pics.team_icons.get(id).map(|e| e.0));
        self.pics.team_icons.retain(|id, _| self.teams.iter().any(|t| t.id == *id && t.last_team_icon_update > 0));
        for (id, stamp) in ask {
            // a changed icon keeps showing the old picture until the new one arrives (no flicker back to the initials)
            let state = match self.pics.team_icons.remove(&id) {
                Some((_, PicState::Ready(old))) => PicState::Ready(old),
                _ => PicState::Loading,
            };
            self.pics.team_icons.insert(id.clone(), (stamp, state));
            self.cmd(Cmd::Media(Key::TeamIcon(id, stamp)));
        }
    }

    /// Keep at most `MAX_PICTURES` attached pictures, `MAX_POSTERS` video posters and `MAX_ICONS` webhook pictures decoded in memory (see
    /// `pictures_to_evict`).
    pub fn evict_pictures(&mut self) {
        let ready = self.pics.files.iter().filter(|(_, st)| matches!(st, PicState::Ready(_) | PicState::Animated(_))).map(|(id, _)| (id.clone(), self.pics.files_drawn.get(id).copied().unwrap_or(0)));
        let (icons, files): (Vec<_>, Vec<_>) = ready.partition(|(id, _)| embeds::is_icon_key(id));
        let (posters, pictures): (Vec<_>, Vec<_>) = files.into_iter().partition(|(id, _)| self.pics.video_len.contains_key(id)); // (known since the poster was made)
        let viewing = self.media.viewer.as_ref().map(|f| f.id.as_str());
        let mut gone = pictures_to_evict(&pictures, MAX_PICTURES, self.frame, viewing);
        gone.extend(pictures_to_evict(&posters, MAX_POSTERS, self.frame, None));
        gone.extend(pictures_to_evict(&icons, MAX_ICONS, self.frame, None));
        for id in gone {
            self.pics.files.remove(&id);
            self.pics.files_drawn.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_evicted_only_when_ready_unseen_and_over_the_limit() {
        let ready = |v: &[(&str, u64)]| v.iter().map(|(i, l)| (i.to_string(), *l)).collect::<Vec<_>>();
        // under the limit: nothing
        assert!(pictures_to_evict(&ready(&[("a", 1), ("b", 2)]), 2, 100, None).is_empty());
        // over the limit: the least recently drawn go first, just enough of them
        let all = ready(&[("a", 10), ("b", 5), ("c", 20), ("d", 1)]);
        assert_eq!(pictures_to_evict(&all, 2, 100, None), ["d", "b"]);
        // anything drawn in the last 3 frames is protected, even if that leaves us over the limit (no refetch loop)
        let busy = ready(&[("a", 99), ("b", 98), ("c", 97), ("d", 96)]);
        assert_eq!(pictures_to_evict(&busy, 2, 100, None), ["d"]);
        assert!(pictures_to_evict(&ready(&[("a", 100), ("b", 99), ("c", 98)]), 1, 100, None).is_empty());
        // the picture in the viewer is never dropped
        assert_eq!(pictures_to_evict(&all, 2, 100, Some("d")), ["b", "a"]);
    }

    #[test]
    fn webhook_pictures_and_video_posters_do_not_crowd_out_attached_ones() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        let t = ctx.load_texture("t", egui::ColorImage::new([1, 1], vec![Color32::BLACK]), Default::default());
        for i in 0..30 {
            app.pics.files.insert(format!("icon:https://x.example/{i}"), PicState::Ready(t.clone()));
            app.pics.files.insert(format!("file{i}"), PicState::Ready(t.clone()));
        }
        for i in 0..MAX_POSTERS + 5 {
            app.pics.files.insert(format!("video{i}"), PicState::Ready(t.clone()));
            app.pics.video_len.insert(format!("video{i}"), 1000);
        }
        app.frame = 100;
        app.evict_pictures();
        let icons = app.pics.files.keys().filter(|k| embeds::is_icon_key(k)).count();
        let posters = app.pics.files.keys().filter(|k| k.starts_with("video")).count();
        assert_eq!((icons, posters, app.pics.files.len() - icons - posters), (30, MAX_POSTERS, MAX_PICTURES));
    }
}
