// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! PDF pages in the file viewer. A PDF is hostile input, so the app never parses one: when the user presses Preview the file is downloaded
//! and each page that is looked at is drawn by its own `matterless-pdf` process (`pdf-helper/`), shut in by the macOS sandbox or on Linux by
//! itself, with a hard memory cap and a time limit, which answers with pixels. Windows has no sandbox for it yet, so no PDF is read
//! there. Whatever goes wrong, the viewer keeps its plain panel (name, size, Save, Open). Nothing is downloaded or drawn before the button is pressed.

use super::*;
use crate::api::{Cancel, CancelOnDrop, Client};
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

/// Why there is no preview: see `video::beside` (a build from source may also lack the helper).
const NO_HELPER: &str = if cfg!(any(target_os = "macos", target_os = "linux")) { "The program that draws PDF pages is not installed next to the app. Use Open or Save." } else { "PDF pages are shown on macOS and Linux only for now: this system has no sandbox for the PDF reader yet. Use Open or Save." };

fn helper() -> Option<&'static Path> {
    static HELPER: OnceLock<Option<PathBuf>> = OnceLock::new();
    HELPER.get_or_init(|| video::beside("matterless-pdf")).as_deref()
}

fn is_pdf(f: &FileInfo) -> bool {
    files::ext_of(&files::safe_name(&f.name)) == "pdf"
}

/// Does the PDF panel of the viewer open for this file? By its name, like `preview::can_text`; what it really is only the helper finds out.
pub fn can_pdf(f: &FileInfo) -> bool {
    is_pdf(f) && (1..=FILE_MAX as i64).contains(&f.size)
}

pub struct Job {
    pub id: String,
    pub page: usize,
    /// See `files::State::life`.
    pub life: u64,
    /// On when the viewer that asked is gone.
    pub closed: Arc<Cancel>,
}

pub struct Drawn {
    /// How many pages the file says it has.
    pages: usize,
    image: ColorImage,
}

/// The helper for one page, in the sandbox.
fn page_helper(page: usize) -> Result<Process, String> {
    Ok(command(helper().ok_or("the PDF helper is missing")?, page))
}

fn command(helper: &Path, page: usize) -> Process {
    let mut cmd = video::sandboxed(helper, "");
    cmd.args([page.to_string(), SIDE.to_string()]);
    cmd.env("MallocLargeCache", "0"); // macOS keeps big freed blocks otherwise: gigabytes in a file with many pictures, whatever the cap says
    cmd
}

/// Draw one page with `helper` (see `command`). Blocking: call from a worker thread.
fn draw(helper: &mut Process, file: Arc<Vec<u8>>, page: usize, cancelled: &dyn Fn() -> bool) -> Result<Drawn, String> {
    let (p, pages) = video::run_once(helper, file, &LIMITS, SIDE, "pages", cancelled)
        .map_err(|e| if e.starts_with("the helper stopped") { "it is damaged or takes too long to draw".into() } else { e })?;
    Ok(Drawn { pages: usize::try_from(pages).unwrap_or(0).max(page + 1), image: ColorImage::from_rgba_premultiplied([p.width, p.height], &p.data) })
}

/// The last file, for its next page.
type Held = Option<(String, Arc<Vec<u8>>)>;

/// Fetch the file, unless it is held, and draw the page. `None`: nobody wants it any more, and the file is forgotten.
fn work<F, D>(job: &Job, held: &mut Held, stop: &AtomicBool, fetch: F, draw: D) -> Option<Result<Drawn, String>>
where
    F: FnOnce() -> Result<Vec<u8>, String>,
    D: FnOnce(Arc<Vec<u8>>, &dyn Fn() -> bool) -> Result<Drawn, String>,
{
    let cancelled = || stop.load(Ordering::Relaxed) || job.closed.is_on();
    let file = match held.take().filter(|(id, _)| *id == job.id) {
        _ if cancelled() => return None,
        Some((_, b)) => Ok(b),
        None => fetch().map(Arc::new),
    };
    let result = file.and_then(|b| {
        if cancelled() {
            return Err("cancelled".into());
        }
        *held = Some((job.id.clone(), b.clone()));
        draw(b, &cancelled)
    });
    if cancelled() {
        *held = None;
        return None;
    }
    Some(result)
}

/// The thread that downloads and draws, one page at a time, so there is never more than one PDF helper per session. A viewer that closes, a
/// sign-out or a server switch ends the download or the helper that is running (`work`); `None` forgets the file held between two pages.
pub(crate) fn spawn_thread(c: Client, out: Out, stop: Arc<AtomicBool>) -> std::sync::mpsc::Sender<Option<Job>> {
    spawn_with(page_helper, c, out, stop)
}

fn spawn_with(helper: fn(usize) -> Result<Process, String>, c: Client, out: Out, stop: Arc<AtomicBool>) -> std::sync::mpsc::Sender<Option<Job>> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<Job>>();
    std::thread::spawn(move || {
        let mut held = None;
        while let Ok(job) = rx.recv() {
            let Some(job) = job else {
                held = None;
                continue;
            };
            let fetch = || c.until(&job.closed).file_bytes(&job.id, FILE_MAX).map_err(|e| format!("it could not be downloaded: {e}"));
            if let Some(result) = work(&job, &mut held, &stop, fetch, |b, cancelled| draw(&mut helper(job.page)?, b, job.page, cancelled)) {
                out.send(Evt::PdfPage { id: job.id, life: job.life, page: job.page, result });
            }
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
    closed: CancelOnDrop,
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
            if helper().is_none() {
                return muted(ui, NO_HELPER);
            }
            muted(ui, "Preview downloads the file and draws its pages here. That happens in a separate program without access to the contents of your files or the network, and nothing in the PDF is run.");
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
            let job = Job { id: v.id.clone(), page, life, closed: v.closed.0.clone() };
            self.cmd(Cmd::Pdf(Some(job)));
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
        v.on_page(&self.ctx, 0, page_helper(0).and_then(|mut h| draw(&mut h, Arc::new(file.into_bytes()), 0, &|| false)));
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
    fn a_pdf_is_only_asked_for_after_the_click_and_the_worker_hears_that_the_viewer_closed() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
            app.ctx.clone().run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
            sent.try_iter().filter_map(|c| if let Cmd::Pdf(j) = c { Some(j) } else { None }).collect::<Vec<_>>()
        };
        let open = |app: &mut App| app.viewer = Some(file("a", "x.pdf", 9));
        frame(&mut app); // the demo's sign-in
        open(&mut app);
        for _ in 0..3 {
            assert!(frame(&mut app).is_empty() && app.fl.pdf.is_some(), "nothing before the click");
        }
        let click = |app: &mut App| app.fl.pdf.as_mut().unwrap().wanted = true; // all the button does
        click(&mut app);
        let job = frame(&mut app).pop().unwrap().unwrap();
        assert!((job.id.as_str(), job.page) == ("a", 0) && !job.closed.is_on());
        assert!(frame(&mut app).is_empty());
        app.viewer = None;
        assert!(matches!(frame(&mut app)[..], [None]) && job.closed.is_on());
        // burned while the window is hidden: gone before any other frame
        open(&mut app);
        frame(&mut app);
        click(&mut app);
        let job = frame(&mut app).pop().unwrap().unwrap();
        let p: Post = serde_json::from_value(serde_json::json!({ "id": "p", "user_id": "u", "channel_id": "c", "message": "", "metadata": { "files": [{ "id": "a", "name": "x.pdf", "size": 9 }] } })).unwrap();
        app.scrub_burn(&p);
        assert!(app.fl.pdf.is_none() && job.closed.is_on());
        // a sign-out (`files::State::reset`) or a dropped app (server switch)
        open(&mut app);
        frame(&mut app);
        click(&mut app);
        let job = frame(&mut app).pop().unwrap().unwrap();
        app.fl.reset();
        assert!(job.closed.is_on());
    }

    #[test]
    fn a_closed_viewer_or_a_sign_out_stops_the_work_wherever_it_is() {
        let job = || Job { id: "a".into(), page: 0, life: 0, closed: Arc::default() };
        let (stop, bytes) = (AtomicBool::new(false), || Ok(vec![1]));
        let mut held = None;
        // the whole way, then the second page without a download, then another file
        assert!(matches!(work(&job(), &mut held, &stop, bytes, |_, _| drawn(1, 1)), Some(Ok(_))) && held.is_some());
        assert!(matches!(work(&job(), &mut held, &stop, || panic!("it is held"), |_, _| drawn(1, 1)), Some(Ok(_))));
        assert!(matches!(work(&Job { id: "b".into(), ..job() }, &mut held, &stop, || Err("no".into()), |_, _| panic!("nothing to draw")), Some(Err(_))) && held.is_none());
        // closed during the download: no helper is started
        let j = job();
        let fetch = || {
            j.closed.cancel();
            bytes()
        };
        assert!(work(&j, &mut held, &stop, fetch, |_, _| panic!("a helper was started")).is_none() && held.is_none());
        assert!(work(&j, &mut held, &stop, || panic!("a download was started"), |_, _| drawn(1, 1)).is_none());
        // signed out while the helper draws
        let draw = |_, cancelled: &dyn Fn() -> bool| {
            stop.store(true, Ordering::Relaxed);
            assert!(cancelled());
            drawn(1, 1)
        };
        assert!(work(&job(), &mut held, &stop, bytes, draw).is_none() && held.is_none());
    }

    #[test]
    fn a_download_past_the_limit_fails() {
        let reply = |n: usize| [format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").into_bytes(), vec![b'x'; n]].concat();
        let get = |n: usize| Client::from_token(&crate::api::tests::serve(reply(n)), "t").unwrap().file_bytes("abc", 1 << 20).map_err(|e| e.to_string());
        assert_eq!(get(1 << 20).unwrap().len(), 1 << 20);
        assert!(get((1 << 20) + 1).is_err());
    }

    /// The thread itself, first on a server that stops in the middle of the file, then with a helper that never ends.
    #[test]
    #[cfg(unix)]
    fn closing_the_viewer_frees_the_thread_for_the_next_file() {
        let endless = |_| {
            let mut p = Process::new("/bin/sleep");
            p.arg("60");
            Ok(p)
        };
        for in_download in [true, false] {
            let (url, there) = crate::api::tests::stuck(if in_download { b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n%PDF" } else { b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n%PDF" });
            let (tx, rx) = std::sync::mpsc::sync_channel(9);
            let jobs = spawn_with(endless, Client::from_token(&url, "t").unwrap(), Out(tx, egui::Context::default(), None), Arc::default());
            let closed = Arc::new(Cancel::default());
            jobs.send(Some(Job { id: "abc".into(), page: 0, life: 0, closed: closed.clone() })).unwrap();
            let _open = there.recv().unwrap();
            std::thread::sleep(Duration::from_millis(300)); // long enough to be reading, or to have started the helper
            let begun = std::time::Instant::now();
            closed.cancel();
            jobs.send(Some(Job { id: "../x".into(), page: 7, life: 0, closed: Arc::default() })).unwrap(); // (refused before anything is sent)
            let Ok(Evt::PdfPage { page: 7, result: Err(_), .. }) = rx.recv_timeout(Duration::from_secs(20)) else { panic!("the closed one answered, or nothing did") };
            assert!(begun.elapsed() < Duration::from_millis(1500), "download {in_download}: {:?}", begun.elapsed());
        }
    }

    /// What reaches the thread's own download: `FILE_MAX`, not the size the message claims.
    #[test]
    fn the_worker_stops_a_file_that_is_bigger_than_it_said() {
        let n = FILE_MAX as usize + 1;
        let reply = [format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").into_bytes(), vec![b'x'; n]].concat();
        let (tx, rx) = std::sync::mpsc::sync_channel(9);
        let jobs = spawn_thread(Client::from_token(&crate::api::tests::serve(reply), "t").unwrap(), Out(tx, egui::Context::default(), None), Arc::default());
        jobs.send(Some(Job { id: "abc".into(), page: 0, life: 0, closed: Arc::default() })).unwrap();
        let Ok(Evt::PdfPage { result: Err(e), .. }) = rx.recv_timeout(Duration::from_secs(60)) else { panic!("it was taken") };
        assert!(e.contains("downloaded"), "{e}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_helper_runs_only_in_the_macos_sandbox() {
        let cmd = command(Path::new("/A.app/Contents/MacOS/matterless-pdf"), 6);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!((cmd.get_program().to_str(), args[0].as_ref(), &args[2..]), (Some("/usr/bin/sandbox-exec"), "-D", &["-p".into(), include_str!("helper.sb").into(), "/A.app/Contents/MacOS/matterless-pdf".into(), "6".into(), "2048".into()][..]));
        assert_eq!(args[1], "HELPER=/A.app/Contents/MacOS/matterless-pdf");
        assert_eq!(cmd.get_envs().map(|(k, _)| k.to_str().unwrap()).collect::<Vec<_>>(), ["MallocLargeCache"]);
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
        let work = std::thread::spawn(move || draw(&mut page_helper(0).unwrap(), Arc::new(text.into_bytes()), 0, &|| false));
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
        assert!(start.elapsed() < LIMITS.time + Duration::from_secs(2) && why.contains("too long"));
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
            for page in 0..draw(&mut page_helper(0).unwrap(), file.clone(), 0, &|| false).unwrap().pages {
                let t = std::time::Instant::now();
                draw(&mut page_helper(page).unwrap(), file.clone(), page, &|| false).unwrap();
                println!("page {}: {:?}", page + 1, t.elapsed());
            }
        }
        assert!(draw(&mut page_helper(0).unwrap(), Arc::new(b"nonsense".to_vec()), 0, &|| false).is_err_and(|e| e.contains("not a PDF")));
    }
}
