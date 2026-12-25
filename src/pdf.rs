// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! PDF pages in the file viewer. A PDF is hostile input, so the app never parses one: when the user presses Preview the file is downloaded
//! and each page that is looked at is drawn by its own `matterless-pdf` process (`pdf-helper/`), which has no files, network or environment
//! of ours, a hard memory cap and a time limit, and answers with pixels. Whatever goes wrong there, the viewer keeps its plain panel (name,
//! size, Save, Open). Nothing is downloaded or drawn before the button is pressed.

use super::*;
use crate::api::Client;
use crate::video::{self, Limits};
use crate::worker::Out;
use egui::{ColorImage, TextureHandle};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Largest PDF downloaded for a preview.
const FILE_MAX: u64 = 32 << 20;
/// Pages beyond this are not offered.
const PAGES_MAX: usize = 5000;
/// Longest side of a drawn page, in pixels (also the largest picture every graphics card takes).
const SIDE: u32 = 2048;
/// One page. The helper caps its own memory at 768 MiB; the watch on resident memory is the second line.
const LIMITS: Limits = Limits { time: Duration::from_secs(12), rss_kib: 1 << 20 };
/// Pixels of drawn pages kept, for paging back and forth.
const CACHE_BYTES: usize = 64 << 20;

fn helper() -> Option<&'static Path> {
    static HELPER: OnceLock<Option<PathBuf>> = OnceLock::new();
    HELPER.get_or_init(|| video::beside("matterless-pdf")).as_deref()
}

fn is_pdf(f: &FileInfo) -> bool {
    files::ext_of(&files::safe_name(&f.name)) == "pdf"
}

/// Can the viewer offer a preview of this file? By its name, like `preview::can_text`; what the file really is only the helper finds out.
pub fn can_pdf(f: &FileInfo) -> bool {
    is_pdf(f) && (1..=FILE_MAX as i64).contains(&f.size) && helper().is_some()
}

pub struct Job {
    pub id: String,
    pub page: usize,
    /// See `files::State::life`.
    pub life: u64,
}

pub struct Drawn {
    /// How many pages the file says it has.
    pages: usize,
    image: ColorImage,
}

/// Draw one page. Blocking: call from a worker thread.
fn draw(file: Arc<Vec<u8>>, page: usize) -> Result<Drawn, String> {
    let helper = helper().ok_or("the PDF helper is missing")?;
    let mut cmd = if cfg!(target_os = "macos") { video::sandboxed(helper, "") } else { Process::new(helper) };
    cmd.env_clear().args([page.to_string(), SIDE.to_string()]);
    cmd.env("MallocLargeCache", "0"); // macOS keeps big freed blocks otherwise: gigabytes in a file with many pictures, whatever the cap says
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root); // Windows system libraries are found through it
    }
    let (p, pages) = video::run_once(&mut cmd, file, &LIMITS, SIDE, "pages")
        .map_err(|e| if e.starts_with("the helper stopped") { "it is damaged, or needs too much memory or time".into() } else { e })?;
    Ok(Drawn { pages: usize::try_from(pages).unwrap_or(0).max(page + 1), image: ColorImage::from_rgba_premultiplied([p.width, p.height], &p.data) })
}

/// The thread that downloads and draws, one page at a time, so there is never more than one PDF helper per session. It keeps the last file
/// for the next page; `None` (the viewer closed) forgets it. Only the newest request matters.
/// shortcut: a download that is running when the viewer closes is not cut off (120 s at most), like the video player's.
pub(crate) fn spawn_thread(c: Client, out: Out, stop: Arc<AtomicBool>) -> std::sync::mpsc::Sender<Option<Job>> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<Job>>();
    std::thread::spawn(move || {
        let mut held: Option<(String, Arc<Vec<u8>>)> = None;
        while let Ok(mut job) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
            held = held.filter(|(id, _)| job.as_ref().is_some_and(|j| j.id == *id));
            let Some(Job { id, page, life }) = job else { continue };
            let file = match &held {
                Some((_, b)) => Ok(b.clone()),
                None => c.file_bytes(&id, FILE_MAX).map(Arc::new).map_err(|e| format!("it could not be downloaded: {e}")),
            };
            let result = file.and_then(|b| {
                held = Some((id.clone(), b.clone()));
                draw(b, page)
            });
            out.send(Evt::PdfPage { id, life, page, result });
        }
    });
    tx
}

/// A PDF in the viewer.
#[derive(Default)]
pub struct View {
    id: String,
    /// The user pressed Preview.
    wanted: bool,
    page: usize,
    /// 0 until a page was drawn.
    pages: usize,
    /// The page the helper is working on.
    waiting: Option<usize>,
    /// The page that could not be drawn, and why.
    failed: Option<(usize, String)>,
    shown: VecDeque<(usize, TextureHandle)>,
}

impl View {
    pub fn new(id: &str) -> View {
        View { id: id.into(), ..Default::default() }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The page to ask the helper for now, if any: one at a time, and none before Preview was pressed.
    fn next_job(&mut self) -> Option<usize> {
        let have = self.shown.iter().any(|(n, _)| *n == self.page) || self.failed.as_ref().is_some_and(|(n, _)| *n == self.page);
        if !self.wanted || self.waiting.is_some() || have {
            return None;
        }
        self.waiting = Some(self.page);
        self.waiting
    }

    fn on_page(&mut self, ctx: &egui::Context, page: usize, result: Result<Drawn, String>) {
        if self.waiting != Some(page) {
            return;
        }
        self.waiting = None;
        match result {
            Ok(d) => {
                self.pages = d.pages.min(PAGES_MAX);
                self.shown.push_back((page, ctx.load_texture("pdf-page", d.image, egui::TextureOptions::LINEAR)));
                while self.shown.len() > 1 && self.shown.iter().map(|(_, t)| t.byte_size()).sum::<usize>() > CACHE_BYTES {
                    self.shown.pop_front();
                }
            }
            Err(e) => self.failed = Some((page, clean_to(&e, 200))),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, height: f32) {
        let muted = |ui: &mut egui::Ui, t: &str| drop(ui.label(crate::kit::muted(t)));
        if !self.wanted {
            // Windows has no such lock yet: do not claim it
            let locked = if cfg!(unix) { " without access to your files or the network" } else { "" };
            muted(ui, &format!("Preview downloads the file and draws its pages here. That happens in a separate program{locked}, and nothing in the PDF is run."));
            ui.add_space(8.0);
            self.wanted = crate::kit::primary(ui, "Preview", true);
            return;
        }
        if self.pages > 1 {
            ui.horizontal(|ui| {
                let last = self.pages - 1;
                let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
                let (back, on) = (key(egui::Key::ArrowLeft) | key(egui::Key::PageUp), key(egui::Key::ArrowRight) | key(egui::Key::PageDown));
                if ui.add_enabled(self.page > 0, egui::Button::new("Previous page")).on_hover_text("Left arrow").clicked() || back {
                    self.page = self.page.saturating_sub(1);
                }
                if ui.add_enabled(self.page < last, egui::Button::new("Next page")).on_hover_text("Right arrow").clicked() || on {
                    self.page = (self.page + 1).min(last);
                }
                muted(ui, &format!("Page {} of {}{}", self.page + 1, self.pages, if self.pages == PAGES_MAX { " (later pages are not shown)" } else { "" }));
            });
        }
        if let Some((_, t)) = self.shown.iter().find(|(n, _)| *n == self.page) {
            let size = t.resolution_vec2();
            egui::ScrollArea::vertical().id_salt((&self.id, self.page)).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                let k = (ui.available_width() / size.x).min(2.0 * height / size.y); // a very tall page is not blown up to the full width
                let r = ui.vertical_centered(|ui| ui.add(egui::Image::new((t.id(), size)).fit_to_exact_size(size * k))).inner;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Page {}", self.page + 1)));
            });
        } else if let Some((_, why)) = self.failed.as_ref().filter(|(n, _)| *n == self.page) {
            muted(ui, &format!("{} cannot be shown here: {why}.", if self.pages == 0 { "This PDF" } else { "This page" }));
            if ui.button("Try again").clicked() {
                self.failed = None;
            }
        } else {
            muted(ui, if self.pages == 0 { "Loading PDF…" } else { "Drawing the page…" });
        }
    }
}

impl App {
    /// The PDF part of the viewer: draws it and asks for the page it needs next.
    pub(crate) fn pdf_ui(&mut self, ui: &mut egui::Ui, height: f32) {
        let life = self.fl.life;
        let Some(v) = self.fl.pdf.as_mut() else { return };
        v.ui(ui, height);
        if let Some(page) = v.next_job() {
            let id = v.id.clone();
            self.cmd(Cmd::Pdf(Some(Job { id, page, life })));
        }
    }

    /// Drop the drawn pages, and the file the worker holds.
    pub(crate) fn close_pdf(&mut self) {
        if self.fl.pdf.take().is_some_and(|v| v.wanted) {
            self.cmd(Cmd::Pdf(None));
        }
    }

    pub(crate) fn on_pdf_page(&mut self, id: &str, life: u64, page: usize, result: Result<Drawn, String>) {
        if life == self.fl.life
            && let Some(v) = self.fl.pdf.as_mut().filter(|v| v.id == id)
        {
            v.on_page(&self.ctx, page, result);
        }
    }
}

impl App {
    /// The demo's PDF, drawn by the real helper when it was built (`cargo build -p pdf-helper`).
    pub(crate) fn demo_pdf(&mut self) {
        let text = "0.12 0.33 0.75 rg 0 742 595 100 re f 1 g BT /F 30 Tf 50 780 Td (Fourth quarter report) Tj ET 0.2 g BT /F 15 Tf 50 690 Td 24 TL (Messages sent rose by a third.) Tj T* (Median send time fell to 41 ms.) Tj T* (Nobody missed the old client.) Tj ET 0.12 0.33 0.75 rg 60 420 70 90 re 160 420 70 130 re 260 420 70 160 re 360 420 70 200 re f";
        let file = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 5 0 R]>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>> endobj\n4 0 obj <</Length {}>>\nstream\n{text}\nendstream endobj\n5 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>> endobj\ntrailer <</Root 1 0 R>>\n",
            text.len()
        );
        let mut v = View { wanted: true, waiting: Some(0), ..View::new("f-report") };
        v.on_page(&self.ctx, 0, draw(Arc::new(file.into_bytes()), 0));
        self.fl.pdf = Some(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(pages: usize, side: usize) -> Result<Drawn, String> {
        Ok(Drawn { pages, image: ColorImage::filled([side, side], egui::Color32::WHITE) })
    }

    fn file(id: &str, name: &str, size: i64) -> FileInfo {
        FileInfo { id: id.into(), name: name.into(), size, ..Default::default() }
    }

    #[test]
    fn nothing_is_asked_for_before_preview_is_pressed_and_then_one_page_at_a_time() {
        let ctx = egui::Context::default();
        let mut v = View::new("a");
        assert_eq!(v.next_job(), None);
        v.wanted = true;
        assert_eq!((v.next_job(), v.next_job()), (Some(0), None));
        v.page = 3; // paging on while the first is drawn
        assert_eq!(v.next_job(), None);
        v.on_page(&ctx, 7, drawn(9, 1)); // never asked for
        assert_eq!((v.pages, v.shown.len()), (0, 0));
        v.on_page(&ctx, 0, drawn(9, 1));
        assert_eq!((v.pages, v.next_job()), (9, Some(3)));
        v.on_page(&ctx, 3, Err("it took too long to read\u{202E}".into()));
        assert_eq!((v.next_job(), v.failed.as_ref().map(|f| f.1.as_str())), (None, Some("it took too long to read"))); // not asked again and again
        v.page = 0;
        assert_eq!(v.next_job(), None); // still kept
        v.failed = None; // Try again
        v.page = 3;
        assert_eq!(v.next_job(), Some(3));
    }

    #[test]
    fn kept_pages_and_the_page_count_are_bounded() {
        let ctx = egui::Context::default();
        let mut v = View { wanted: true, ..View::new("a") };
        for page in 0..8 {
            v.page = page;
            assert_eq!(v.next_job(), Some(page));
            v.on_page(&ctx, page, drawn(usize::MAX, 2048)); // 16 MiB each
        }
        assert_eq!(v.shown.iter().map(|s| s.0).collect::<Vec<_>>(), [4, 5, 6, 7]);
        assert_eq!(v.pages, PAGES_MAX);
    }

    #[test]
    fn only_a_pdf_by_name_of_a_sensible_size_is_offered() {
        assert!(is_pdf(&file("a", "Report.PDF", 1)) && !is_pdf(&file("a", "x.pdf.exe", 1)) && !is_pdf(&file("a", "pdf", 1)));
        for size in [0, -1, FILE_MAX as i64 + 1] {
            assert!(!can_pdf(&file("a", "x.pdf", size)));
        }
    }

    #[test]
    fn closing_the_viewer_or_changing_the_session_drops_the_pages() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        frame(&mut app);
        app.fl.pdf = Some(View { wanted: true, waiting: Some(0), ..View::new("a") });
        let life = app.fl.life;
        app.on_pdf_page("b", life, 0, drawn(1, 1)); // another file
        app.on_pdf_page("a", life + 1, 0, drawn(1, 1)); // another session
        assert!(app.fl.pdf.as_ref().unwrap().shown.is_empty());
        app.on_pdf_page("a", life, 0, drawn(1, 1));
        assert_eq!(app.fl.pdf.as_ref().unwrap().shown.len(), 1);
        frame(&mut app); // no viewer is open
        assert!(app.fl.pdf.is_none());
        app.on_pdf_page("a", life, 0, drawn(1, 1)); // too late: nothing comes back
        assert!(app.fl.pdf.is_none());
    }

    #[test]
    fn every_state_draws() {
        let ctx = egui::Context::default();
        let mut v = View::new("a");
        let frame = |v: &mut View, events| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| v.ui(ui, 500.0)).textures_delta.clear();
        };
        frame(&mut v, vec![]);
        assert!(!v.wanted);
        v.wanted = true;
        frame(&mut v, vec![]); // loading
        v.next_job();
        v.on_page(&ctx, 0, drawn(2, 4));
        let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        frame(&mut v, key(egui::Key::ArrowRight));
        assert_eq!(v.page, 1);
        frame(&mut v, key(egui::Key::PageDown)); // the last page stays
        assert_eq!(v.page, 1);
        v.next_job();
        v.on_page(&ctx, 1, Err("no".into()));
        frame(&mut v, key(egui::Key::PageUp));
        frame(&mut v, key(egui::Key::ArrowLeft));
        assert_eq!(v.page, 0);
    }

    /// Needs `cargo build -p pdf-helper` first; run with --ignored: ten forms that each draw the next one ten times.
    #[test]
    #[ignore]
    fn the_window_keeps_drawing_while_an_endless_page_is_ended() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        let mut text = String::from("%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 500 500]/Contents 4 0 R/Resources<</XObject<</F 5 0 R>>>>>> endobj\n4 0 obj <</Length 5>>\nstream\n/F Do\nendstream endobj\n");
        for i in 5..15 {
            text += &format!("{i} 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 500 500]/Resources<</XObject<</F {} 0 R>>>>/Length 60>>\nstream\n{}\nendstream endobj\n", i + 1, "/F Do ".repeat(10));
        }
        text += "15 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 500 500]/Length 12>>\nstream\n0 0 9 9 re f\nendstream endobj\ntrailer <</Root 1 0 R>>\n";
        app.viewer = Some(file("a", "x.pdf", 1));
        app.fl.pdf = Some(View { wanted: true, waiting: Some(0), ..View::new("a") });
        let (ctx, start) = (app.ctx.clone(), std::time::Instant::now());
        let work = std::thread::spawn(move || draw(Arc::new(text.into_bytes()), 0));
        let mut frames = vec![];
        while !work.is_finished() {
            let t = std::time::Instant::now();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
            frames.push(t.elapsed());
            std::thread::sleep(Duration::from_millis(16));
        }
        let why = work.join().unwrap().err().unwrap();
        frames.sort();
        println!("ended after {:?} ({why}); {} frames, median {:?}, 99% {:?}, worst {:?}", start.elapsed(), frames.len(), frames[frames.len() / 2], frames[frames.len() * 99 / 100], frames[frames.len() - 1]);
        assert!(start.elapsed() < LIMITS.time + Duration::from_secs(2) && why.contains("too much"));
    }

    /// Needs `cargo build -p pdf-helper` first; run with --ignored. The hostile files are tested in `pdf-helper/tests`.
    #[test]
    #[ignore]
    fn the_real_helper_draws_in_its_sandbox() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        app.demo_pdf();
        let v = app.fl.pdf.as_ref().unwrap();
        assert_eq!((v.pages, v.shown[0].1.resolution(), &v.failed), (2, [1447, 2048], &None));
        // PDF_TEST_FILE: also time every page of a real file, as the app would draw it
        if let Ok(f) = std::env::var("PDF_TEST_FILE") {
            let file = Arc::new(std::fs::read(f).unwrap());
            for page in 0..draw(file.clone(), 0).unwrap().pages {
                let t = std::time::Instant::now();
                draw(file.clone(), page).unwrap();
                println!("page {}: {:?}", page + 1, t.elapsed());
            }
        }
        assert!(draw(Arc::new(b"nonsense".to_vec()), 0).is_err_and(|e| e.contains("not a PDF")));
    }
}
