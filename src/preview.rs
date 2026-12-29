// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The file viewer (spec 073): a picture (with next and previous), the plain text of a file or the pages of a PDF (`pdf.rs`), and copying a public link. The rules at
//! the top are pure and tested. A file's bytes, name, type and size are hostile; its text is only ever drawn as plain labels.

use super::*;

/// Largest file read for a text preview, and what is kept of it.
pub const TEXT_MAX: u64 = 1 << 20;
const MAX_LINES: usize = 5000;
const MAX_COLS: usize = 1000;
/// Types shown as text, by the (sanitised) name's extension. Showing source is harmless: nothing is run or rendered.
const TEXT_EXT: [&str; 34] = [
    "txt", "md", "log", "json", "csv", "tsv", "yaml", "yml", "toml", "ini", "conf", "xml", "diff", "patch", "rs", "go", "c", "h", "cpp", "hpp", "java", "kt", "swift", "py", "rb", "js", "ts", "sh", "sql", "css", "html", "htm", "svg", "php",
];
pub const LINK_HINT: &str = "Anyone with the link can see the file without signing in";

pub fn is_gif(f: &FileInfo) -> bool {
    f.mime_type.eq_ignore_ascii_case("image/gif") || (f.mime_type.starts_with("application/octet-stream") && clean_name(&f.name).to_ascii_lowercase().ends_with(".gif"))
}

/// Drawn as a picture: a GIF, or an image the server made a preview for.
pub fn is_picture(f: &FileInfo) -> bool {
    is_gif(f) || (f.has_preview_image && f.mime_type.starts_with("image/"))
}

/// May this file be read as text in the app?
pub fn can_text(f: &FileInfo) -> bool {
    !is_picture(f) && (0..=TEXT_MAX as i64).contains(&f.size) && TEXT_EXT.contains(&files::ext_of(&files::safe_name(&f.name)).as_str())
}

/// The viewer's height that is not what is shown (margins, the close button, the name, the buttons), and the least that is shown.
const VIEWER_CHROME: f32 = 150.0;
const VIEWER_LEAST: f32 = 80.0;

/// A row of the Files window as the viewer wants it (the list only tells us a picture has a preview).
pub fn row_info(r: &files::Row) -> FileInfo {
    let gif = r.raw_name.to_ascii_lowercase().ends_with(".gif");
    let mime = if gif { "image/gif" } else if r.thumb { "image/*" } else if r.video { "video/*" } else { "" };
    FileInfo { id: r.id.clone(), name: r.raw_name.clone(), size: r.size, mime_type: mime.into(), has_preview_image: r.thumb, ..Default::default() }
}

/// Has the viewer something to show for this file?
pub fn can_view(f: &FileInfo) -> bool {
    is_picture(f) || can_text(f) || crate::pdf::can_pdf(f)
}

/// Is this one for the player (where the video helper runs)? A `burn`-on-read file is never put on the disk, so there only what fits in memory.
pub fn can_play(f: &FileInfo, burn: bool) -> bool {
    let max = if burn { video::MAX_PREVIEW_BYTES } else { crate::settings::play_max() };
    (1..=max as i64).contains(&f.size) && (is_sound(f) || f.mime_type.starts_with("video/"))
}

/// A sound file, by its name.
pub fn is_sound(f: &FileInfo) -> bool {
    ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac"].contains(&files::ext_of(&files::safe_name(&f.name)).as_str())
}

/// The lines to draw: bounded in number and length, without control or reordering characters. A zero byte means it is not text.
pub fn text_lines(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.contains(&0) {
        return Err("This does not look like a text file.".into());
    }
    let all = String::from_utf8_lossy(bytes);
    let mut rest = all.lines();
    let mut out: Vec<String> = rest
        .by_ref()
        .take(MAX_LINES)
        .map(|l| {
            let cut = l.char_indices().nth(MAX_COLS).map(|(i, _)| i);
            let l = l[..cut.unwrap_or(l.len())].replace('\t', "    ");
            let mut s: String = text::clean_name(&l).chars().filter(|c| !c.is_control()).collect();
            if cut.is_some() {
                s.push('…');
            }
            s
        })
        .collect();
    if rest.next().is_some() {
        out.push("… (the rest is not shown: Save the file to read it all)".into());
    }
    Ok(out)
}

/// A link from the server that may go to the clipboard: a bounded http(s) address, written out by the URL parser.
pub fn safe_link(raw: &str) -> Option<String> {
    if raw.len() > 2048 || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let u = url::Url::parse(raw).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some()).then(|| u.to_string())
}

/// The picture before and after `current` among `files`, its position (from 1) and how many there are.
fn neighbours<'a>(files: impl Iterator<Item = &'a FileInfo>, current: &str) -> Option<(Option<&'a FileInfo>, Option<&'a FileInfo>, usize, usize)> {
    let all: Vec<&FileInfo> = files.filter(|f| is_picture(f)).collect();
    let i = all.iter().position(|f| f.id == current)?;
    Some((i.checked_sub(1).map(|p| all[p]), all.get(i + 1).copied(), i + 1, all.len()))
}

/// The text in the viewer: `lines` is None while it is on its way.
pub struct Text {
    id: String,
    lines: Option<Result<Vec<String>, String>>,
}

impl App {
    /// Ask for the public link of a file; the newest request wins. Never for a burn-on-read file (it is view only).
    pub fn copy_public_link(&mut self, id: &str) {
        if !self.caps.public_link || safe_id(id).is_err() || self.is_burn_file(id) {
            return;
        }
        self.fl.link_seq += 1;
        self.note("Getting the public link…".into(), None);
        self.cmd(Cmd::PublicLink { id: id.to_string(), life: self.fl.life, seq: self.fl.link_seq });
    }

    pub fn on_public_link(&mut self, life: u64, seq: u64, result: Result<String, String>) {
        if life != self.fl.life || seq != self.fl.link_seq {
            return; // an earlier request or session must not replace the clipboard
        }
        match result {
            Ok(link) => {
                let host = embeds::host_of(&link); // the server chose the address: say whose it is
                self.ctx.copy_text(link);
                self.note(format!("Public link to {host} copied. {LINK_HINT}."), None);
            }
            Err(e) => self.note(format!("Could not get a public link: {}", clean_to(&e, 200)), None),
        }
    }

    pub fn on_file_text(&mut self, id: String, life: u64, result: Result<Vec<String>, String>) {
        if life != self.fl.life {
            return;
        }
        if let Some(t) = self.fl.preview.as_mut().filter(|t| t.id == id && t.lines.is_none()) {
            t.lines = Some(result.map_err(|e| clean_to(&e, 200)));
        }
    }

    /// The pictures next to `id` in the channel's loaded messages, else in the open thread's.
    fn picture_neighbours(&self, id: &str) -> Option<(Option<FileInfo>, Option<FileInfo>, usize, usize)> {
        let found = neighbours(self.posts.iter().flat_map(|p| &p.metadata.files), id).or_else(|| neighbours(self.thread.iter().flat_map(|t| t.posts.iter()).flat_map(|p| &p.metadata.files), id))?;
        Some((found.0.cloned(), found.1.cloned(), found.2, found.3))
    }

    /// A GIF's still thumbnail has the same id as the GIF itself: forget it, so the viewer fetches the animation.
    pub(crate) fn drop_still(&mut self, f: &FileInfo) {
        if is_gif(f) && f.size <= media::GIF_MAX_BYTES as i64 && !matches!(self.pics.files.get(&f.id), Some(PicState::Animated(_))) {
            self.pics.files.remove(&f.id);
        }
    }

    /// The viewer: a window over everything, Esc or a click outside closes it.
    pub(crate) fn show_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.media.viewer.clone() else {
            self.fl.preview = None;
            self.close_pdf();
            return;
        };
        let screen = ui.ctx().content_rect().size();
        let picture = is_picture(&f);
        let pdf = !picture && crate::pdf::can_pdf(&f);
        if self.fl.pdf.as_ref().is_some_and(|v| !pdf || v.id != f.id) {
            self.close_pdf();
        }
        // ask for what is shown, when it is not here or on its way
        if picture {
            self.fl.preview = None;
            if !self.pics.files.contains_key(&f.id) {
                let animated = is_gif(&f) && f.size <= media::GIF_MAX_BYTES as i64;
                self.pics.want_files.borrow_mut().push((f.id.clone(), if animated { Want::Gif } else { Want::Picture }));
            }
            self.pics.seen_files.borrow_mut().push(f.id.clone());
        } else if pdf {
            self.fl.preview = None;
            self.fl.pdf.get_or_insert_with(|| crate::pdf_view::View::new(&f.id));
        } else if self.fl.preview.as_ref().is_none_or(|t| t.id != f.id) {
            let ok = can_text(&f);
            self.fl.preview = Some(Text { id: f.id.clone(), lines: (!ok).then(|| Err("This file cannot be shown here.".into())) });
            if ok {
                self.cmd(Cmd::FileText { id: f.id.clone(), life: self.fl.life });
            }
        }
        let burn = self.is_burn_file(&f.id); // view only
        let near = if picture { self.picture_neighbours(&f.id) } else { None };
        let text = self.fl.preview.take();
        let (mut act, mut link, mut notes): (Option<bool>, bool, (bool, bool, bool)) = (None, false, Default::default());
        let mut save_as = false;
        let mut go: Option<FileInfo> = None;
        let mut close = false;
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("picture_viewer"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ui.ctx(), |ui| {
                crate::a11y::window(ui, &f.name);
                // the save lines get their room below: what is shown shrinks for them, and they scroll when even that is not enough
                let notes_room = files::notes_height(&self.fl, ui).min((screen.y - VIEWER_CHROME - VIEWER_LEAST).max(0.0));
                let room = (screen.y - VIEWER_CHROME - notes_room).max(VIEWER_LEAST);
                if picture {
                    let shown = match self.pics.files.get(&f.id) {
                        Some(PicState::Animated(a)) => {
                            let (t, wait) = a.at(self.now);
                            if let Some(wait) = wait {
                                ui.ctx().request_repaint_after(wait);
                            }
                            Some(t)
                        }
                        Some(PicState::Ready(t)) => Some(t),
                        _ => None,
                    };
                    if let Some(t) = shown {
                        let natural = t.resolution_vec2();
                        // fit the window, enlarging a small picture by at most 2x
                        let scale = ((screen.x * 0.8) / natural.x.max(1.0)).min((screen.y * 0.75).min(room) / natural.y.max(1.0)).clamp(0.01, 2.0);
                        ui.add(egui::Image::new((t.id(), natural)).fit_to_exact_size(natural * scale).corner_radius(8));
                    } else {
                        let missing = matches!(self.pics.files.get(&f.id), Some(PicState::Missing));
                        ui.add_space(crate::kit::CONTROL_H); // the close button must not cover the status text
                        let _status = ui.label(RichText::new(if missing { "This picture could not be loaded." } else { "Loading picture…" }).color(pal().muted));
                        #[cfg(test)]
                        crate::icons::SEEN.with(|s| s.borrow_mut().push(("viewer status".into(), _status.rect)));
                    }
                } else {
                    ui.set_width((screen.x * 0.8).min(900.0));
                    ui.add_space(crate::kit::CONTROL_H); // the close button must not cover the text's scroll bar
                    match text.as_ref().and_then(|t| t.lines.as_ref()) {
                        _ if pdf => self.pdf_ui(ui, (screen.y * 0.7).min(screen.y - 210.0 - notes_room).max(VIEWER_LEAST), burn),
                        None => drop(ui.label(RichText::new("Loading…").color(pal().muted))),
                        Some(Err(e)) => drop(ui.label(RichText::new(e).color(pal().muted))),
                        Some(Ok(lines)) if lines.is_empty() => drop(ui.label(RichText::new("The file is empty.").color(pal().muted))),
                        Some(Ok(lines)) => {
                            let row = ui.text_style_height(&egui::TextStyle::Monospace);
                            egui::ScrollArea::both().id_salt(&f.id).min_scrolled_height(0.0).max_height((screen.y * 0.7).min(room)).auto_shrink([false, true]).show_rows(ui, row, lines.len(), |ui, range| {
                                for l in &lines[range] {
                                    ui.add(egui::Label::new(RichText::new(l).monospace().color(pal().text)).extend().selectable(!burn));
                                }
                            });
                        }
                    }
                }
                ui.label(RichText::new(format!("{} ({})", clean_name(&f.name), media::human_size(f.size))).color(pal().muted));
                ui.horizontal(|ui| {
                    if let Some((prev, next, n, of)) = &near
                        && *of > 1
                    {
                        let (left, right) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)));
                        if ui.add_enabled(prev.is_some(), egui::Button::new("Previous")).on_hover_text("Left arrow").clicked() || left {
                            go = prev.clone();
                        }
                        if ui.add_enabled(next.is_some(), egui::Button::new("Next")).on_hover_text("Right arrow").clicked() || right {
                            go = next.clone();
                        }
                        ui.label(RichText::new(format!("{n} of {of}")).color(pal().muted));
                    }
                    if burn {
                        return;
                    }
                    if ui.button("Save").on_hover_text("Save to your Downloads folder").clicked() {
                        act = Some(false);
                    }
                    save_as = ui.button("Save as…").on_hover_text("Choose where to save it").clicked();
                    if files::can_open(&f.name) && ui.button("Open").on_hover_text("Open with the program your system uses for it").clicked() {
                        act = Some(true);
                    }
                    link = self.caps.public_link && ui.button("Copy public link").on_hover_text(LINK_HINT).clicked();
                });
                if notes_room > 0.0 {
                    egui::ScrollArea::vertical().id_salt("viewer-notes").min_scrolled_height(0.0).max_height(notes_room).auto_shrink([false, true]).show(ui, |ui| {
                        notes = files::note_row(&self.fl, ui);
                        crate::a11y::reveal(ui);
                    });
                }
                let corner = ui.min_rect().right_top() + egui::vec2(-16.0, 16.0);
                close = crate::kit::media_close(ui, corner).clicked();
            });
        self.fl.preview = text;
        if let Some(open) = act {
            self.file_action(&f.id, &f.name, open);
        }
        if save_as {
            self.save_as(&f.id, &f.name);
        }
        if link {
            self.copy_public_link(&f.id);
        }
        self.note_clicks(notes);
        if close || resp.should_close() {
            self.media.viewer = None;
            self.fl.preview = None;
            self.close_pdf();
        } else if go.is_some() {
            self.media.viewer = go;
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, mime: &str, preview: bool) -> FileInfo {
        FileInfo { id: id.into(), name: name.into(), mime_type: mime.into(), has_preview_image: preview, size: 10, ..Default::default() }
    }

    #[test]
    fn text_is_bounded_and_cleaned() {
        assert_eq!(text_lines(b"a\r\n\tb\x1b[31m \xe2\x80\xaec\n").unwrap(), ["a", "    b[31m c"]);
        assert_eq!(text_lines(&[0xff, b'x']).unwrap(), ["\u{FFFD}x"]);
        assert!(text_lines(b"MZ\0\0").is_err());
        let long = text_lines("é".repeat(5000).as_bytes()).unwrap();
        assert_eq!(long[0].chars().count(), MAX_COLS + 1);
        let many = text_lines("x\n".repeat(MAX_LINES + 50).as_bytes()).unwrap();
        assert_eq!(many.len(), MAX_LINES + 1);
        assert!(many[MAX_LINES].contains("not shown"));
    }

    #[test]
    fn only_small_files_with_a_text_name_are_read() {
        assert!(can_text(&file("a", "notes.TXT", "", false)) && can_text(&file("a", "../x.rs", "application/x-evil", false)));
        assert!(!can_text(&file("a", "x.pdf", "text/plain", false)) && !can_text(&file("a", "x.txt.exe", "text/plain", false)));
        assert!(!can_text(&FileInfo { size: TEXT_MAX as i64 + 1, ..file("a", "x.txt", "", false) }));
        assert!(!can_text(&file("a", "shot.svg", "image/svg+xml", true)), "a picture is shown as a picture");
    }

    #[test]
    fn sound_files_are_known_by_name_and_bounded() {
        assert!(is_sound(&file("a", "Song.MP3", "", false)) && is_sound(&file("a", "x.opus", "text/plain", false)));
        assert!(!is_sound(&file("a", "x.mp3.exe", "audio/mpeg", false)) && !is_sound(&file("a", "x.mid", "audio/midi", false)));
        let can = |name, mime, size, burn| can_play(&FileInfo { size, ..file("a", name, mime, false) }, burn);
        assert!(can("x.mp3", "", 9, true) && can("x.mov", "video/quicktime", 9, true) && !can("x.mp3", "", 0, false) && !can("x.txt", "text/plain", 9, false));
        let (memory, all) = (video::MAX_PREVIEW_BYTES as i64, crate::settings::play_max() as i64);
        assert!(can("x.mp3", "", all, false) && !can("x.mp3", "", all + 1, false) && can("x.mp3", "", memory, true) && !can("x.mp3", "", memory + 1, true));
    }

    #[test]
    fn links_must_be_plain_web_addresses() {
        assert_eq!(safe_link("https://chat.example.com/files/a/public?h=b").as_deref(), Some("https://chat.example.com/files/a/public?h=b"));
        for bad in ["", "javascript:alert(1)", "file:///etc/passwd", "https://a.example/ b", "https://a.example/\nrm", "/files/a", &format!("https://a.example/{}", "x".repeat(2100))] {
            assert_eq!(safe_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn next_and_previous_skip_what_is_not_a_picture() {
        let all = [file("a", "a.png", "image/png", true), file("t", "t.txt", "text/plain", false), file("b", "b.gif", "image/gif", false), file("c", "c.jpg", "image/jpeg", true)];
        let (p, n, at, of) = neighbours(all.iter(), "b").unwrap();
        assert_eq!((p.unwrap().id.as_str(), n.unwrap().id.as_str(), at, of), ("a", "c", 2, 3));
        assert!(neighbours(all.iter(), "a").unwrap().0.is_none() && neighbours(all.iter(), "c").unwrap().1.is_none());
        assert!(neighbours(all.iter(), "t").is_none());
    }

    fn app() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        app.logged_in = true;
        app.caps.public_link = true;
        app
    }

    #[test]
    fn switching_channel_closes_the_viewer() {
        let mut app = app();
        app.media.viewer = Some(file("t", "a.txt", "text/plain", false));
        app.fl.preview = Some(Text { id: "t".into(), lines: Some(Ok(vec!["secret".into()])) });
        app.open_channel(app.channels[0].id.clone());
        assert!(app.media.viewer.is_none() && app.fl.preview.is_none());
    }

    #[test]
    fn a_gifs_still_thumbnail_is_dropped_before_viewing() {
        let mut app = app();
        app.pics.files.insert("g".into(), PicState::Missing);
        app.pics.files.insert("p".into(), PicState::Missing);
        app.drop_still(&file("g", "a.gif", "image/gif", true));
        app.drop_still(&file("p", "a.png", "image/png", true));
        assert!(!app.pics.files.contains_key("g") && app.pics.files.contains_key("p"));
    }

    #[test]
    fn a_burn_file_gets_no_public_link_and_stale_answers_are_dropped() {
        let mut app = app();
        app.burn.files.borrow_mut().insert("b".into());
        app.copy_public_link("b");
        assert_eq!(app.fl.link_seq, 0);
        app.copy_public_link("a");
        app.copy_public_link("c");
        let waiting = app.fl.note.as_ref().map(|n| n.text().to_string());
        app.on_public_link(app.fl.life, app.fl.link_seq - 1, Err("old request".into()));
        app.on_public_link(app.fl.life + 1, app.fl.link_seq, Err("old session".into()));
        assert_eq!(app.fl.note.as_ref().map(|n| n.text().to_string()), waiting);
        app.on_public_link(app.fl.life, app.fl.link_seq, Err("refused".into()));
        assert!(app.fl.note.as_ref().is_some_and(|n| n.text().contains("refused")));
        app.on_public_link(app.fl.life, app.fl.link_seq, Ok("https://files.example.net/files/x/public?h=1".into()));
        assert!(app.fl.note.as_ref().is_some_and(|n| n.text().contains("to files.example.net copied")));
    }

    #[test]
    fn the_viewers_close_button_closes_it() {
        for name in [("p", "a.png", "image/png"), ("t", "a.txt", "text/plain")] {
            let ctx = egui::Context::default();
            let mut app = demo::app(&ctx, "main");
            let frame = |app: &mut App, events| {
                crate::icons::SEEN.with(|s| s.borrow_mut().clear());
                crate::demo::frame(app, events);
            };
            frame(&mut app, vec![]);
            app.media.viewer = Some(file(name.0, name.1, name.2, name.0 == "p"));
            (0..3).for_each(|_| frame(&mut app, vec![]));
            let seen = |what: &str| crate::icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == what).map(|(_, r)| *r));
            let close = seen("media close").expect("a close button");
            if let Some(status) = seen("viewer status") {
                assert!(!status.intersects(close), "{status:?} under {close:?}");
            }
            assert_eq!(seen("viewer status").is_some(), name.0 == "p");
            let at = close.center();
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(&mut app, vec![egui::Event::PointerMoved(at), press(true)]);
            frame(&mut app, vec![press(false)]);
            assert!(app.media.viewer.is_none(), "{}", name.1);
        }
    }

    #[test]
    fn the_viewer_moves_with_the_arrows_and_late_answers_are_dropped() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = crate::demo::frame;
        frame(&mut app, vec![]);
        app.posts.truncate(1);
        app.posts[0].metadata.files = vec![file("p1", "a.png", "image/png", true), file("p2", "b.png", "image/png", true)];
        app.media.viewer = Some(app.posts[0].metadata.files[0].clone());
        frame(&mut app, vec![]);
        let right = egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, vec![right]);
        assert_eq!(app.media.viewer.as_ref().unwrap().id, "p2");
        // text: an answer for another file or another session changes nothing
        app.media.viewer = Some(file("t1", "a.txt", "text/plain", false));
        frame(&mut app, vec![]);
        app.on_file_text("t2".into(), app.fl.life, Ok(vec!["other".into()]));
        app.on_file_text("t1".into(), app.fl.life + 1, Ok(vec!["old".into()]));
        assert!(app.fl.preview.as_ref().unwrap().lines.is_none());
        app.on_file_text("t1".into(), app.fl.life, Ok(vec!["hello".into()]));
        frame(&mut app, vec![]);
        assert_eq!(app.fl.preview.as_ref().unwrap().lines, Some(Ok(vec!["hello".to_string()])));
        app.media.viewer = None;
        frame(&mut app, vec![]);
        assert!(app.fl.preview.is_none(), "the text is not kept once the viewer is closed");
        // a public link is only asked for when the server allows it
        app.copy_public_link("p1");
        assert_eq!(app.fl.link_seq, 0);
        app.caps.public_link = true;
        app.copy_public_link("p1");
        assert_eq!(app.fl.link_seq, 1);
    }
}
