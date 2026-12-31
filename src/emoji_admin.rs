// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Custom emoji" window: the server's emoji (searchable, with who added each), adding one and deleting one, as far as my roles allow.
//! The list and the pictures are `custom_emoji::State`'s; this only changes them after the server says yes.

use super::*;
use crate::admin::{Access, Answer, Confirm};
use crate::custom_emoji::{Emoji, parse_one};
use std::path::{Path, PathBuf};

/// The server refuses a request body over 512 KiB (`MaxEmojiFileSize`); this leaves room for the rest of the form.
pub const MAX_BYTES: u64 = (512 << 10) - 1024;
/// The largest picture the server takes (`MaxEmojiOriginalWidth`); it shrinks it to 128 px itself.
const MAX_SIDE: u32 = 1028;
const ROW_H: f32 = 34.0;

#[derive(Default)]
pub struct Manage {
    query: String,
    name: String,
    /// The picture chosen for the next upload.
    pub file: Option<PathBuf>,
    /// The search hits, kept while the query and the list (its version) are the same.
    hits: Option<(String, u64, Vec<Emoji>)>,
    /// The last outcome, and whether it was a failure.
    note: Option<(String, bool)>,
    /// The open delete question, and the id it is about.
    confirm: Option<(Confirm, String)>,
}

fn may_add(a: Option<&Access>) -> bool {
    a.is_some_and(|a| a.may("create_emojis"))
}

/// As the server decides it: `delete_emojis`, and for another person's emoji `delete_others_emojis` too.
fn may_delete(a: Option<&Access>, me: &str, creator: &str) -> bool {
    a.is_some_and(|a| a.may("delete_emojis") && (creator == me || a.may("delete_others_emojis")))
}

/// What was typed as the server will store it (no colons, lower case).
fn wanted_name(typed: &str) -> String {
    typed.trim().trim_matches(':').to_lowercase()
}

/// Why `name` cannot be a new emoji's name.
fn name_error(name: &str, taken: bool) -> Option<&'static str> {
    if !crate::api::valid_emoji_name(name) {
        Some("Use letters, digits, - _ and + (64 at most).")
    } else if emoji::lookup(name).is_some() {
        Some("That is the name of a standard emoji.")
    } else if taken {
        Some("The server already has an emoji with that name.")
    } else {
        None
    }
}

/// The picture at `path` if the server can take it, with the file extension it goes up under (the server picks its GIF handling by it).
/// Runs on a worker thread. Links are refused, the size is bounded before reading, and only the header is decoded.
pub fn read_image(path: &Path) -> Result<(Vec<u8>, &'static str), String> {
    use std::io::Read;
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Links are not uploaded; choose the file itself.".into());
    }
    let (file, len) = attach::open_file(path)?;
    let too_big = || "The picture must be at most 511 KB.".to_string();
    if len > MAX_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("cannot read the file: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_big());
    }
    let ext = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::Gif) => "gif",
        _ => return Err("Only PNG, GIF and JPEG pictures can be emoji.".into()),
    };
    let sides = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| e.to_string())?.into_dimensions();
    match sides {
        Ok((w, h)) if w <= MAX_SIDE && h <= MAX_SIDE => Ok((bytes, ext)),
        Ok(_) => Err(format!("The picture must be at most {MAX_SIDE} x {MAX_SIDE} pixels.")),
        Err(_) => Err("That file is not a readable picture.".into()),
    }
}

impl App {
    pub(crate) fn open_emoji_manage(&mut self) {
        self.emoji_mgr = Some(Manage::default());
        self.load_admin_access(); // my roles may have changed since sign-in
        if self.custom.retry() {
            self.cmd(Cmd::CustomEmoji);
        }
    }

    /// Somebody added one (mine too: `add` replaces by name and id).
    pub(crate) fn on_emoji_live(&mut self, e: Emoji) {
        self.custom.add_live(e);
        self.prepared.borrow_mut().clear();
    }

    pub(crate) fn on_emoji_added(&mut self, r: Result<serde_json::Value, (String, bool)>) {
        let r = r.and_then(|v| parse_one(&v).ok_or_else(|| ("the server's answer could not be read".to_string(), true)));
        match r {
            Ok(e) => {
                let note = format!("Added :{}:", e.name);
                let name = e.name.clone();
                self.custom.add(e);
                self.prepared.borrow_mut().clear();
                // only the form that was sent is emptied: a window reopened meanwhile may hold the next one
                if let Some(m) = &mut self.emoji_mgr
                    && wanted_name(&m.name) == name
                {
                    (m.name, m.file) = Default::default();
                }
                self.emoji_done(note, false);
            }
            Err((e, true)) => self.emoji_unsure("added", &e),
            Err((e, false)) => self.emoji_done(format!("Could not add the emoji: {}", clean_to(&e, 200)), true),
        }
    }

    pub(crate) fn on_emoji_deleted(&mut self, id: String, r: Result<(), (String, bool)>) {
        match r {
            Ok(()) => {
                self.custom.remove(&id);
                self.prepared.borrow_mut().clear();
                self.emoji_done("Emoji deleted.".into(), false);
            }
            Err((e, true)) => self.emoji_unsure("deleted", &e),
            Err((e, false)) => self.emoji_done(format!("Could not delete the emoji: {}", clean_to(&e, 200)), true),
        }
    }

    /// No clear answer: say so, and read the list again to show what is true.
    fn emoji_unsure(&mut self, done: &str, why: &str) {
        self.emoji_done(format!("No clear answer from the server ({}): the emoji may have been {done}. Check the list before trying again.", clean_to(why, 200)), true);
        self.custom.started();
        self.cmd(Cmd::CustomEmoji);
    }

    /// The outcome goes into the window, or to the status line when it was closed meanwhile.
    fn emoji_done(&mut self, note: String, failed: bool) {
        self.emoji_busy = false;
        match &mut self.emoji_mgr {
            Some(m) => m.note = Some((note, failed)),
            None if failed => self.status = note,
            None => self.notice(note),
        }
    }

    /// Demo mode sends nothing.
    fn send_emoji(&mut self, m: &mut Manage, cmd: Cmd) {
        if self.demo.is_some() {
            m.note = Some(("Demo mode: nothing was sent.".into(), true));
        } else {
            self.emoji_busy = true;
            m.note = None;
            self.cmd(cmd);
        }
    }

    pub(crate) fn show_emoji_manage(&mut self, ui: &mut egui::Ui) {
        let Some(mut m) = self.emoji_mgr.take() else { return };
        let access = self.admin.emoji_access();
        let me = self.my_id().to_string();
        let now = ui.input(|i| i.time);
        let screen = ui.ctx().content_rect().size();
        let off = self.caps.no_custom_emoji;
        let add = may_add(access) && !off;
        let wanted = wanted_name(&m.name);
        let error = if wanted.is_empty() { None } else { name_error(&wanted, self.custom.id(&wanted).is_some()) };
        let busy = self.emoji_busy;
        let found: &[Emoji] = if m.query.trim().trim_matches(':').is_empty() {
            self.custom.all()
        } else {
            let version = self.custom.version();
            if m.hits.as_ref().is_none_or(|(q, v, _)| *q != m.query || *v != version) {
                m.hits = Some((m.query.clone(), version, self.custom.search(&m.query, usize::MAX).into_iter().cloned().collect()));
            }
            m.hits.as_ref().map_or(&[], |(_, _, hits)| hits)
        };
        let (mut choose, mut upload, mut ask_delete, mut unknown) = (false, false, None, Vec::new());
        let mut query = m.query.clone();
        let resp = crate::dialog::Dialog::new("custom_emoji", "Custom emoji").width(440.0).height((screen.y * 0.7).clamp(280.0, 560.0)).grow(true).keep_on_backdrop().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if add {
                    crate::kit::Field::new("Name of a new emoji", &mut m.name).hint("party_parrot").max(66).error(error.unwrap_or("")).help("PNG, GIF or JPEG, up to 511 KB and 1028 x 1028 pixels.").show(ui);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        choose = crate::kit::secondary(ui, "Choose a picture…", !busy);
                        ui.add_space(8.0);
                        upload = crate::kit::primary(ui, "Add emoji", !busy && m.file.is_some() && !wanted.is_empty() && error.is_none());
                        ui.add_space(8.0);
                        if let Some(f) = &m.file {
                            ui.add(egui::Label::new(crate::kit::caption(&clean_name(&upload_name(f)))).truncate());
                        }
                    });
                } else if off {
                    ui.label(crate::kit::caption("Custom emoji are switched off on this server."));
                } else if access.is_some() {
                    ui.label(crate::kit::caption("Your account may not add custom emoji on this server."));
                }
                if let Some((note, failed)) = &m.note {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(note).size(12.0).color(if *failed { pal().error } else { pal().muted })).wrap());
                }
                ui.add_space(8.0);
                crate::kit::search_field(ui, ui.make_persistent_id("emoji-manage-q"), &mut query, "Search custom emoji", 64);
                ui.add_space(6.0);
                if found.is_empty() {
                    let why = match self.custom.error() {
                        Some(e) => format!("Custom emoji could not be loaded: {}", clean_name(e)),
                        None if self.custom.loading() => "Loading…".into(),
                        None if self.custom.all().is_empty() => "The server has no custom emoji.".into(),
                        None => "No emoji match".into(),
                    };
                    ui.label(RichText::new(why).color(pal().muted));
                }
                egui::ScrollArea::vertical().auto_shrink([false, true]).show_rows(ui, ROW_H, found.len(), |ui, range| {
                    for e in &found[range] {
                        let drawn = ui.horizontal(|ui| {
                            ui.set_height(ROW_H);
                            let (rect, _) = ui.allocate_exact_size(vec2(28.0, ROW_H), Sense::hover());
                            if let Some(t) = self.custom.texture_at(&e.name, now, true) {
                                let (w, h) = media::fit_size(t.resolution()[0] as i64, t.resolution()[1] as i64, 26.0, 26.0);
                                egui::Image::new((t.id(), vec2(w, h))).paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(w, h)));
                            }
                            ui.add_space(6.0);
                            let by = match self.names.get(&e.creator_id) {
                                _ if e.creator_id == me => Some("added by you".to_string()),
                                Some(n) => Some(format!("added by {}", clean_name(n))),
                                None => {
                                    if !e.creator_id.is_empty() {
                                        unknown.push(e.creator_id.clone());
                                    }
                                    None
                                }
                            };
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if may_delete(access, &me, &e.creator_id) {
                                    let r = ui.add_enabled(!busy, egui::Button::new(RichText::new("Delete").size(12.0).color(pal().error)));
                                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !busy, format!("Delete :{}:", e.name)));
                                    if r.clicked() {
                                        ask_delete = Some((e.id.clone(), e.name.clone()));
                                    }
                                }
                                if let Some(by) = by {
                                    ui.add(egui::Label::new(crate::kit::caption(&by)).truncate());
                                }
                                // last: a name of 64 letters is cut before it pushes the button out of the window
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(format!(":{}:", e.name)).color(pal().body)).truncate()));
                            });
                        });
                        crate::tether::mark(ui, "emoji", &e.id, drawn.response.rect);
                    }
                    crate::a11y::reveal(ui);
                });
            });
        });
        m.query = query;
        for id in unknown {
            self.lookup(&id);
        }
        if choose {
            self.attach.pickers += 1;
            attach::pick(ui.ctx(), &self.attach_tx, attach::Dest::Emoji);
        }
        if upload && let Some(path) = m.file.clone() {
            self.send_emoji(&mut m, Cmd::EmojiAdd { me: me.clone(), name: wanted, path });
        }
        if let Some((id, name)) = ask_delete {
            let q = Confirm::new(&self.server, "Delete", &format!("emoji :{name}:"), "It is removed for everyone, also from messages and reactions that use it.").risk("This cannot be undone.").target(crate::tether::key("emoji", &id));
            m.confirm = Some((q, id));
        }
        // drawn after the window, so on top of it
        let asking = m.confirm.is_some();
        if let Some((mut q, id)) = m.confirm.take() {
            match q.show(ui) {
                Answer::Pending => m.confirm = Some((q, id)),
                Answer::Confirmed => self.send_emoji(&mut m, Cmd::EmojiDelete(id)),
                Answer::Cancelled => {}
            }
        }
        if asking || !resp.close {
            self.emoji_mgr = Some(m);
        }
        if self.custom.has_wants() {
            ui.ctx().request_repaint(); // the pictures are asked for after this frame
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn access(perms: &[&str]) -> Access {
        Access::from_roles(&["system_user".to_string()], &json!([{ "permissions": perms }]))
    }

    #[test]
    fn permissions_follow_the_server_rules() {
        assert!(!may_add(None) && !may_delete(None, "me", "me"));
        assert!(may_add(Some(&access(&["create_emojis"]))) && !may_add(Some(&access(&["delete_emojis"]))));
        let own = access(&["delete_emojis"]);
        assert!(may_delete(Some(&own), "me", "me") && !may_delete(Some(&own), "me", "other") && !may_delete(Some(&own), "me", ""));
        assert!(may_delete(Some(&access(&["delete_emojis", "delete_others_emojis"])), "me", "other"));
        assert!(!may_delete(Some(&access(&["delete_others_emojis"])), "me", "other"));
        let admin = Access::from_roles(&["system_admin".to_string()], &json!([]));
        assert!(may_add(Some(&admin)) && may_delete(Some(&admin), "me", "other"));
    }

    #[test]
    fn the_window_lists_emoji_and_offers_delete_only_when_allowed() {
        store::set_demo(); // no config file is written
        for (perms, offered) in [(&["delete_emojis", "create_emojis"][..], true), (&[][..], false)] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut a = App::new(ctx.clone(), Default::default(), None);
            a.me = serde_json::from_value(json!({"id": "u1", "username": "tj"})).ok();
            a.custom.set_list(Ok(vec![Emoji { id: "e1".into(), name: "party".into(), creator_id: "u1".into() }]));
            a.open_emoji_manage();
            a.on_admin_access(Ok(access(perms)));
            // the window-wide keys are its own while it is open (bead mtl-govl)
            let key = egui::Event::Key { key: egui::Key::K, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
            ctx.run_ui(egui::RawInput { events: vec![key], ..Default::default() }, |ui| a.shortcuts(ui)).textures_delta.clear();
            assert!(a.switcher.is_none() && a.any_modal());
            let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 800.0))), ..Default::default() };
            let mut labels = Vec::new();
            for _ in 0..3 {
                let mut out = ctx.run_ui(input(), |ui| a.show_emoji_manage(ui));
                out.textures_delta.clear();
                if let Some(t) = out.platform_output.accesskit_update {
                    labels = t.nodes.iter().filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string)).collect();
                }
            }
            let has = |s: &str| labels.iter().any(|l| l == s);
            assert!(has(":party:") && has("added by you"), "{labels:?}");
            assert_eq!((has("Delete :party:"), has("Add emoji")), (offered, offered), "{labels:?}");
            if offered {
                a.caps.no_custom_emoji = true;
                let mut out = ctx.run_ui(input(), |ui| a.show_emoji_manage(ui));
                out.textures_delta.clear();
                let nodes = out.platform_output.accesskit_update.unwrap().nodes;
                let labels: Vec<_> = nodes.iter().filter_map(|(_, n)| n.label().or(n.value())).collect();
                assert!(!labels.contains(&"Add emoji") && labels.contains(&"Custom emoji are switched off on this server."), "{labels:?}");
            }
            // the server's yes changes the list
            a.on_emoji_added(Ok(json!({"id": "e2", "name": "wave2", "creator_id": "u1"})));
            a.on_emoji_deleted("e1".into(), Ok(()));
            assert!(a.custom.id("wave2") == Some("e2") && a.custom.id("party").is_none());
            // a lost reply says so, and a late success leaves a newer form alone
            a.emoji_busy = true;
            a.emoji_mgr.as_mut().unwrap().name = "next".into();
            a.on_emoji_added(Ok(json!({"id": "e3", "name": "late", "creator_id": "u1"})));
            assert!(!a.emoji_busy && a.emoji_mgr.as_ref().unwrap().name == "next");
            a.on_emoji_deleted("e2".into(), Err(("timeout".into(), true)));
            assert!(a.emoji_mgr.as_ref().unwrap().note.as_ref().unwrap().0.contains("may have been deleted"));
        }
    }

    #[test]
    fn names_are_checked_as_the_server_does() {
        assert_eq!(wanted_name(" :Party_Parrot: "), "party_parrot");
        assert_eq!(name_error("party_parrot", false), None);
        assert!(name_error("a b", false).is_some() && name_error("../x", false).is_some() && name_error(&"x".repeat(65), false).is_some());
        assert!(name_error("smile", false).is_some(), "a standard emoji");
        assert!(name_error("party_parrot", true).is_some(), "taken");
    }

    #[test]
    fn only_small_real_pictures_are_read() {
        let d = std::env::temp_dir().join(format!("matterless-emoji-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let write = |n: &str, b: &[u8]| {
            let p = d.join(n);
            std::fs::write(&p, b).unwrap();
            p
        };
        let png = |side: u32| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(side, side).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert_eq!(read_image(&write("a.bin", &png(4))).unwrap().1, "png", "by content, not by name");
        assert!(read_image(&write("b.png", &png(MAX_SIDE + 1))).is_err(), "too many pixels");
        assert!(read_image(&write("c.png", b"not a picture")).is_err());
        assert!(read_image(&write("d.png", &png(4)[..12])).is_err(), "cut off");
        assert!(read_image(&write("e.png", &vec![0; MAX_BYTES as usize + 1])).is_err(), "too big");
        assert!(read_image(&d).is_err(), "a folder");
        #[cfg(unix)]
        {
            let link = d.join("link.png");
            std::os::unix::fs::symlink(d.join("a.bin"), &link).unwrap();
            assert!(read_image(&link).is_err(), "a link");
        }
        std::fs::remove_dir_all(&d).ok();
    }
}
