// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! PDF pages in the file viewer. A PDF is hostile input, so the app never parses one: when the user presses Preview the file is downloaded
//! and each page that is looked at is drawn by its own `matterless-pdf` process (`pdf-helper/`), shut in by the macOS sandbox or on Linux by
//! itself, with a hard memory cap and a time limit, which answers with pixels. Windows has no sandbox for it yet, so no PDF is read
//! there. Whatever goes wrong, the viewer keeps its plain panel (name, size, Save, Open). Nothing is downloaded or drawn before the button is pressed.

use super::*;
use crate::api::{Cancel, Client};
use crate::video::{self, Limits};
use crate::worker::Out;
use crate::pdf_proto::{RUN_BYTES, Word, parse};
use crate::pdf_text::Text;
#[cfg(any(test, feature = "demo"))]
use crate::pdf_view::View;
use crate::video_proto::{MAX_SIDE, MAX_TEXT, R_DONE, R_ERROR, R_FRAME, R_META, R_TEXT, read_msg, validate_reply};
use egui::ColorImage;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Largest PDF downloaded for a preview.
const FILE_MAX: u64 = 32 << 20;
/// One answer. The helper caps its own memory at 768 MiB; the watch on resident memory is the second line.
const LIMITS: Limits = Limits { time: Duration::from_secs(12), rss_kib: 1 << 20 };

/// Why there is no preview: see `video::beside` (a build from source may also lack the helper).
pub const NO_HELPER: &str = if cfg!(any(target_os = "macos", target_os = "linux")) { "The program that draws PDF pages is not installed next to the app. Use Open or Save." } else { "PDF pages are shown on macOS and Linux only for now: this system has no sandbox for the PDF reader yet. Use Open or Save." };

pub fn helper() -> Option<&'static Path> {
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

/// What the viewer wants of the helper (its arguments: `pdf-helper/src/main.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// See `pdf_proto::part`.
    Draw { page: usize, side: u32, at: (u32, u32) },
    /// The text of the pages from this one on, as many as the helper gives.
    Text(usize),
}

pub struct Job {
    pub id: String,
    pub ask: Ask,
    /// See `files::State::life`.
    pub life: u64,
    /// On when the viewer that asked is gone.
    pub closed: Arc<Cancel>,
}

pub enum Answer {
    /// `pages`: how many the file says it has; `size`: of this one, in hundredths of a point.
    Page { pages: usize, size: (u32, u32), image: ColorImage, words: Vec<Word> },
    /// The text of page after page, ready to be searched: making it takes too long for the UI thread; `cut`: why the helper stopped before it was done.
    Text { pages: Vec<Text>, cut: Option<String> },
}

/// The helper for one answer, in the sandbox.
fn helper_for(ask: Ask) -> Result<Process, String> {
    Ok(command(helper().ok_or("the PDF helper is missing")?, ask))
}

fn command(helper: &Path, ask: Ask) -> Process {
    let mut cmd = video::sandboxed(helper, "");
    match ask {
        Ask::Draw { page, side, at } => cmd.args([page.to_string(), side.to_string(), at.0.to_string(), at.1.to_string()]),
        Ask::Text(from) => cmd.args([from.to_string(), "text".into()]),
    };
    cmd.env("MallocLargeCache", "0"); // macOS keeps big freed blocks otherwise: gigabytes in a file with many pictures, whatever the cap says
    cmd
}

const BROKE: &str = "it is damaged or takes too long to draw";

/// The helper's answer, checked. If it ends too early, the picture or the pages of text that are here already count. The words of `R_TEXT` are cleaned when a `Text` is made of them.
fn read_answer(r: &mut impl Read, ask: Ask) -> Result<Answer, String> {
    let drawing = matches!(ask, Ask::Draw { .. });
    let (mut meta, mut image, mut texts, mut bytes, mut cut) = (String::new(), None, vec![], 0, None);
    loop {
        let (ty, p) = match read_msg(r) {
            Ok(m) => m,
            Err(_) if image.is_some() || !texts.is_empty() => {
                cut = Some(BROKE.into());
                break;
            }
            Err(e) => return Err(format!("the helper stopped: {e}")),
        };
        validate_reply(ty, &p, MAX_SIDE, MAX_SIDE)?;
        match ty {
            R_META if meta.is_empty() => meta = String::from_utf8_lossy(&p).into_owned(),
            R_FRAME if drawing && image.is_none() => {
                let n = |at: usize| u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]) as usize;
                image = Some(ColorImage::from_rgba_premultiplied([n(0), n(4)], &p[16..]));
            }
            // (a page without text still counts, so that empty ones come to an end as well)
            R_TEXT if bytes <= RUN_BYTES + MAX_TEXT && !(drawing && !texts.is_empty()) => {
                bytes += p.len() + 1024;
                texts.push(parse(&p).ok_or("the helper sent text that makes no sense")?);
            }
            R_ERROR => return Err(String::from_utf8_lossy(&p).into_owned()),
            R_DONE => break,
            _ => return Err("unexpected reply".into()),
        }
    }
    let number = |key| video::meta_value(&meta, key).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    match (ask, image) {
        (Ask::Text(_), _) => Ok(Answer::Text { pages: texts.into_iter().map(Text::new).collect(), cut }),
        (_, Some(image)) => Ok(Answer::Page { pages: number("pages") as usize, size: (number("width"), number("height")), image, words: texts.pop().unwrap_or_default() }),
        _ => Err("the helper sent no picture".into()),
    }
}

/// Have `helper` (see `command`) answer. Blocking: call from a worker thread.
fn answer(helper: &mut Process, file: Arc<Vec<u8>>, ask: Ask, cancelled: &dyn Fn() -> bool) -> Result<Answer, String> {
    video::run_once(helper, file, &LIMITS, move |r| read_answer(r, ask), cancelled)
        .map_err(|e| if e.starts_with("the helper stopped") { BROKE.into() } else { e })
}

/// The last file, for its next page.
type Held = Option<(String, Arc<Vec<u8>>)>;

/// Fetch the file, unless it is held, and get the answer. `None`: nobody wants it any more, and the file is forgotten.
fn work<F, D>(job: &Job, held: &mut Held, stop: &AtomicBool, fetch: F, draw: D) -> Option<Result<Answer, String>>
where
    F: FnOnce() -> Result<Vec<u8>, String>,
    D: FnOnce(Arc<Vec<u8>>, &dyn Fn() -> bool) -> Result<Answer, String>,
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

/// The thread that downloads and draws, one answer at a time, so there is never more than one PDF helper per session. A viewer that closes, a
/// sign-out or a server switch ends the download or the helper that is running (`work`); `None` forgets the file held between two pages.
pub(crate) fn spawn_thread(c: Client, out: Out, stop: Arc<AtomicBool>) -> std::sync::mpsc::Sender<Option<Job>> {
    spawn_with(helper_for, c, out, stop)
}

fn spawn_with(helper: fn(Ask) -> Result<Process, String>, c: Client, out: Out, stop: Arc<AtomicBool>) -> std::sync::mpsc::Sender<Option<Job>> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<Job>>();
    std::thread::spawn(move || {
        let mut held = None;
        while let Ok(job) = rx.recv() {
            let Some(job) = job else {
                held = None;
                continue;
            };
            let fetch = || c.until(&job.closed).file_bytes(&job.id, FILE_MAX).map_err(|e| format!("it could not be downloaded: {e}"));
            if let Some(result) = work(&job, &mut held, &stop, fetch, |b, cancelled| answer(&mut helper(job.ask)?, b, job.ask, cancelled)) {
                out.send(Evt::Pdf { id: job.id, life: job.life, ask: job.ask, result });
            }
        }
    });
    tx
}

impl App {
    /// The PDF part of the viewer: draws it and asks for the page it needs next.
    pub(crate) fn pdf_ui(&mut self, ui: &mut egui::Ui, height: f32, burn: bool) {
        let life = self.fl.life;
        let Some(v) = self.fl.pdf.as_mut() else { return };
        v.ui(ui, height, burn);
        if let Some(ask) = v.next_job() {
            if let Some(file) = v.demo.clone() {
                v.on_answer(ui.ctx(), ask, helper_for(ask).and_then(|mut h| answer(&mut h, file, ask, &|| false)));
                return ui.ctx().request_repaint();
            }
            let job = Job { id: v.id.clone(), ask, life, closed: v.closed.0.clone() };
            self.cmd(Cmd::Pdf(Some(job)));
        }
    }

    /// Drop the drawn pages, and the file the worker holds.
    pub(crate) fn close_pdf(&mut self) {
        if self.fl.pdf.take().is_some_and(|v| v.wanted) {
            self.cmd(Cmd::Pdf(None));
        }
    }

    pub(crate) fn on_pdf(&mut self, id: &str, life: u64, ask: Ask, result: Result<Answer, String>) {
        if life == self.fl.life
            && let Some(v) = self.fl.pdf.as_mut().filter(|v| v.id == id)
        {
            v.on_answer(&self.ctx, ask, result);
        }
    }
}

impl App {
    /// The demo's PDF, drawn by the real helper when it was built (`cargo build -p pdf-helper`).
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_pdf(&mut self, closer: bool) {
        let text = "0.12 0.33 0.75 rg 0 742 595 100 re f 1 g BT /F 30 Tf 50 780 Td (Fourth quarter report) Tj ET 0.2 g BT /F 15 Tf 50 690 Td 24 TL (Messages sent rose by a third.) Tj T* (Median send time fell to 41 ms.) Tj T* (Nobody missed the old client.) Tj ET 0.12 0.33 0.75 rg 60 420 70 90 re 160 420 70 130 re 260 420 70 160 re 360 420 70 200 re f";
        let file = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 5 0 R]>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>> endobj\n4 0 obj <</Length {}>>\nstream\n{text}\nendstream endobj\n5 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>> endobj\ntrailer <</Root 1 0 R>>\n",
            text.len()
        );
        self.fl.pdf = Some(View::demo("f-report", file.into_bytes(), closer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Ask = Ask::Draw { page: 0, side: 9, at: (0, 0) };

    fn drawn() -> Result<Answer, String> {
        Ok(Answer::Page { pages: 1, size: (100, 100), image: ColorImage::filled([9, 9], egui::Color32::WHITE), words: vec![] })
    }

    /// Up to the first thing it asks for.
    fn wanting(id: &str) -> (View, Ask) {
        let mut v = View::new(id);
        v.wanted = true;
        egui::Context::default().run_ui(Default::default(), |ui| v.ui(ui, 500.0, false)).textures_delta.clear();
        let ask = v.next_job().unwrap();
        (v, ask)
    }

    fn file(id: &str, name: &str, size: i64) -> FileInfo {
        FileInfo { id: id.into(), name: name.into(), size, ..Default::default() }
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
        let (v, ask) = wanting("a");
        app.fl.pdf = Some(v);
        let life = app.fl.life;
        app.on_pdf("b", life, ask, drawn()); // another file
        app.on_pdf("a", life + 1, ask, drawn()); // another session
        assert_eq!(app.fl.pdf.as_ref().unwrap().pages, 0);
        app.on_pdf("a", life, ask, drawn());
        assert_eq!(app.fl.pdf.as_ref().unwrap().pages, 1);
        frame(&mut app); // no viewer is open
        assert!(app.fl.pdf.is_none());
        app.on_pdf("a", life, ask, drawn()); // too late: nothing comes back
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
        assert!(job.id == "a" && matches!(job.ask, Ask::Draw { page: 0, at: (0, 0), .. }) && !job.closed.is_on());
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
        let job = || Job { id: "a".into(), ask: FIRST, life: 0, closed: Arc::default() };
        let (stop, bytes) = (AtomicBool::new(false), || Ok(vec![1]));
        let mut held = None;
        // the whole way, then the second page without a download, then another file
        assert!(matches!(work(&job(), &mut held, &stop, bytes, |_, _| drawn()), Some(Ok(_))) && held.is_some());
        assert!(matches!(work(&job(), &mut held, &stop, || panic!("it is held"), |_, _| drawn()), Some(Ok(_))));
        assert!(matches!(work(&Job { id: "b".into(), ..job() }, &mut held, &stop, || Err("no".into()), |_, _| panic!("nothing to draw")), Some(Err(_))) && held.is_none());
        // closed during the download: no helper is started
        let j = job();
        let fetch = || {
            j.closed.cancel();
            bytes()
        };
        assert!(work(&j, &mut held, &stop, fetch, |_, _| panic!("a helper was started")).is_none() && held.is_none());
        assert!(work(&j, &mut held, &stop, || panic!("a download was started"), |_, _| drawn()).is_none());
        // signed out while the helper draws
        let draw = |_, cancelled: &dyn Fn() -> bool| {
            stop.store(true, Ordering::Relaxed);
            assert!(cancelled());
            drawn()
        };
        assert!(work(&job(), &mut held, &stop, bytes, draw).is_none() && held.is_none());
    }

    #[test]
    fn an_answer_that_makes_no_sense_is_refused() {
        use crate::pdf_proto::{Gap, encode};
        use crate::video_proto::write_msg;
        let read = |ask, parts: &[(u8, &[u8])]| {
            let mut v = vec![];
            parts.iter().for_each(|(ty, p)| write_msg(&mut v, *ty, &[p]).unwrap());
            read_answer(&mut v.as_slice(), ask)
        };
        let meta: (u8, &[u8]) = (R_META, b"pages=7\nwidth=100\nheight=-5\n");
        let pixels = [&2u32.to_le_bytes()[..], &1u32.to_le_bytes(), &[0; 8], &[255; 8]].concat();
        let pic: (u8, &[u8]) = (R_FRAME, &pixels);
        let done: (u8, &[u8]) = (R_DONE, b"");
        let words = encode(&[Word { gap: Gap::Line, at: [0; 4], text: "x".into() }]);
        let text: (u8, &[u8]) = (R_TEXT, &words);
        let Ok(Answer::Page { pages: 7, size: (100, 0), image, words }) = read(FIRST, &[meta, pic, text, done]) else { panic!("refused") };
        assert_eq!((image.resolution(), words.len()), ([2, 1], 1));
        assert!(matches!(read(Ask::Text(3), &[meta, text, (R_TEXT, b""), done]), Ok(Answer::Text { pages, cut: None }) if pages.len() == 2));
        for bad in [&[meta, text, done][..], &[meta, pic, pic, done], &[meta, pic, text, text, done], &[meta, meta, pic, done], &[meta, pic, (R_TEXT, b"x"), done], &[meta], &[(R_ERROR, b"no")], &[(9, b"")]] {
            assert!(read(FIRST, bad).is_err());
        }
        assert!(read(Ask::Text(0), &[meta, pic, done]).is_err());
        // it died before it was done: at the text of the page, or at a later page
        assert!(matches!(read(FIRST, &[meta, pic]), Ok(Answer::Page { words, .. }) if words.is_empty()));
        assert!(matches!(read(Ask::Text(0), &[meta, text]), Ok(Answer::Text { pages, cut: Some(_) }) if pages.len() == 1));
        assert!(read(Ask::Text(0), &[meta]).is_err());
        // page after page without an end: 1024 bytes are counted for an empty one
        let endless = vec![(R_TEXT, &b""[..]); (RUN_BYTES + MAX_TEXT) / 1024 + 2];
        assert!(read(Ask::Text(0), &endless).is_err_and(|e| e == "unexpected reply"));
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
            jobs.send(Some(Job { id: "abc".into(), ask: FIRST, life: 0, closed: closed.clone() })).unwrap();
            let _open = there.recv().unwrap();
            std::thread::sleep(Duration::from_millis(300)); // long enough to be reading, or to have started the helper
            let begun = std::time::Instant::now();
            closed.cancel();
            jobs.send(Some(Job { id: "../x".into(), ask: Ask::Text(7), life: 0, closed: Arc::default() })).unwrap(); // (refused before anything is sent)
            let Ok(Evt::Pdf { ask: Ask::Text(7), result: Err(_), .. }) = rx.recv_timeout(Duration::from_secs(20)) else { panic!("the closed one answered, or nothing did") };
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
        jobs.send(Some(Job { id: "abc".into(), ask: FIRST, life: 0, closed: Arc::default() })).unwrap();
        let Ok(Evt::Pdf { result: Err(e), .. }) = rx.recv_timeout(Duration::from_secs(60)) else { panic!("it was taken") };
        assert!(e.contains("downloaded"), "{e}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_helper_runs_only_in_the_macos_sandbox() {
        let cmd = command(Path::new("/A.app/Contents/MacOS/matterless-pdf"), Ask::Draw { page: 6, side: 9000, at: (12, 34) });
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!((cmd.get_program().to_str(), args[0].as_ref(), &args[2..]), (Some("/usr/bin/sandbox-exec"), "-D", &["-p".into(), include_str!("helper.sb").into(), "/A.app/Contents/MacOS/matterless-pdf".into(), "6".into(), "9000".into(), "12".into(), "34".into()][..]));
        assert_eq!(args[1], "HELPER=/A.app/Contents/MacOS/matterless-pdf");
        assert_eq!(cmd.get_envs().map(|(k, _)| k.to_str().unwrap()).collect::<Vec<_>>(), ["MallocLargeCache"]);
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
        app.fl.pdf = Some(wanting("a").0);
        let (ctx, start) = (app.ctx.clone(), std::time::Instant::now());
        let work = std::thread::spawn(move || answer(&mut helper_for(FIRST).unwrap(), Arc::new(text.into_bytes()), FIRST, &|| false));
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
        let draw = |file: &Arc<Vec<u8>>, ask| answer(&mut helper_for(ask).unwrap(), file.clone(), ask, &|| false);
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        app.demo_pdf(false);
        let file = app.fl.pdf.as_ref().unwrap().demo.clone().unwrap();
        let Ok(Answer::Page { pages: 2, size: (59_500, 84_200), image, words }) = draw(&file, Ask::Draw { page: 0, side: 8420, at: (9999, 0) }) else { panic!("not drawn") };
        assert_eq!((image.resolution(), words[0].text.as_str(), words.len()), ([2048, 2048], "Fourth", 21));
        let Ok(Answer::Text { pages, .. }) = draw(&file, Ask::Text(0)) else { panic!("not read") };
        assert_eq!((pages.len(), pages[0].all(), pages[1].len()), (2, Text::new(words).all(), 0));
        // PDF_TEST_FILE: also time every page of a real file, whole and a part of it, and reading all its text
        if let Ok(f) = std::env::var("PDF_TEST_FILE") {
            let file = Arc::new(std::fs::read(f).unwrap());
            let Ok(Answer::Page { pages, .. }) = draw(&file, Ask::Draw { page: 0, side: 2048, at: (0, 0) }) else { panic!("not drawn") };
            for page in 0..pages {
                for side in [2048, 8000] {
                    let t = std::time::Instant::now();
                    draw(&file, Ask::Draw { page, side, at: (0, 0) }).unwrap();
                    println!("page {} at {side}: {:?}", page + 1, t.elapsed());
                }
            }
            let (t, mut read) = (std::time::Instant::now(), 0);
            while read < pages {
                let Ok(Answer::Text { pages: p, .. }) = draw(&file, Ask::Text(read)) else { panic!("not read") };
                read += p.len();
            }
            println!("text: {:?}", t.elapsed());
        }
        assert!(draw(&Arc::new(b"nonsense".to_vec()), FIRST).is_err_and(|e| e.contains("not a PDF")));
    }
}
