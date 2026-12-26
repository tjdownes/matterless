// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Video poster frames and playback. The media is untrusted and FFmpeg's demuxers and decoders are large, so decoding happens in a separate process
//! (`video-helper`), one per file, under a deny-default macOS sandbox: no files, no network, no new processes. The helper gets the bytes on
//! stdin (never a path or URL), runs against a wall-clock timeout, and everything it answers is validated before use. Without the helper
//! binary next to the app, or off macOS, videos stay plain file lines.

use crate::audio::{self, Push, Ring};
use crate::media::Rgba;
use crate::video_proto::*;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A video is only previewed when it is at most this big (the poster needs the whole file: the index of an mp4 is often at the end).
pub const MAX_PREVIEW_BYTES: u64 = 16 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);
/// The helper is killed above this much resident memory.
const MAX_RSS_KIB: u64 = 1536 * 1024;
/// Largest poster side asked of the helper.
const POSTER_SIDE: u32 = 640;

/// What the player plays.
pub enum Media {
    Memory(Arc<Vec<u8>>),
    /// Larger than `MAX_PREVIEW_BYTES`: open for reading only, and already deleted, so it is gone when nobody has it open.
    File(File),
}

/// `fill` a file with media, for `Media::File`. No other user can open it, and after a crash nothing is left of it.
pub fn spool(fill: impl FnOnce(&mut File) -> Result<(), String>) -> Result<Media, String> {
    let disk = |e: std::io::Error| format!("no temporary file: {e}");
    let dir = crate::update_download::private_dir(&std::env::temp_dir(), "matterless-play-").map_err(disk)?;
    let path = dir.join("media");
    let files = File::create_new(&path).and_then(|w| Ok((w, File::open(&path)?)));
    let gone = std::fs::remove_file(&path).and(std::fs::remove_dir(&dir));
    let (mut w, r) = files.map_err(disk)?;
    gone.map_err(disk)?;
    fill(&mut w)?;
    Ok(Media::File(r))
}

pub struct Poster {
    pub picture: Rgba,
    pub duration_ms: i64,
}

/// A helper that reads hostile input, next to the app, on the systems where it may run. Video and sound: macOS, which has `sandbox-exec`
/// (mtl-ff4v.1). PDF pages: also Linux, where that program shuts itself in and proves it before it reads anything. Formulas: everywhere,
/// though Windows has no sandbox for them (docs/decisions.md).
pub(crate) fn beside(name: &str) -> Option<PathBuf> {
    may_run(name, std::env::consts::OS).then(|| crate::helper::beside_app(name))??.canonicalize().ok()
}

fn may_run(name: &str, os: &str) -> bool {
    match name {
        "matterless-latex" => true,
        "matterless-pdf" => matches!(os, "macos" | "linux"),
        _ => os == "macos",
    }
}

pub fn helper_path() -> Option<PathBuf> {
    beside("video-helper").filter(|p| quotable(&p.to_string_lossy()))
}

/// Whether `ffmpeg_rule` may put this path into the text of the profile: nothing in it ends the quoted string. (The helper's own path is a
/// parameter of the profile, not text, and every path on Windows has a backslash.)
fn quotable(path: &str) -> bool {
    !path.contains(['"', '\\', '\n'])
}

/// The rule for reading FFmpeg's libraries: the app bundle's own (a release: `tools/bundle-macos.sh` copies them to `Contents/Frameworks`),
/// or else Homebrew's (a development build).
fn ffmpeg_rule(helper: &Path) -> String {
    match helper.parent().and_then(Path::parent).map(|c| c.join("Frameworks")).filter(|d| d.is_dir()) {
        Some(d) => format!("(allow file-read* (subpath \"{}\"))", d.display()),
        None => include_str!("ffmpeg.sb").into(),
    }
}

/// `helper` with a clean environment, on macOS under the sandbox: `src/helper.sb` and `more` rules. (Elsewhere a helper is only started when it
/// shuts itself in, or needs no sandbox: `beside`.) Files that the app has open can still pass: the helpers close them (`inherited.rs`).
pub(crate) fn sandboxed(helper: &Path, more: &str) -> Process {
    let mut cmd = Process::new(if cfg!(target_os = "macos") { Path::new("/usr/bin/sandbox-exec") } else { helper });
    if cfg!(target_os = "macos") {
        cmd.arg("-D").arg(format!("HELPER={}", helper.display())).arg("-p").arg(format!("{}{more}", include_str!("helper.sb"))).arg(helper);
    }
    cmd.env_clear();
    cmd
}

/// Resident memory of a process in KiB, from `ps` (no unsafe code needed). None if it cannot be read.
fn rss_kib(pid: u32) -> Option<u64> {
    let o = Process::new("/bin/ps").args(["-o", "rss=", "-p", &pid.to_string()]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&o.stdout).trim().parse().ok()
}

pub(crate) fn meta_value(text: &str, key: &str) -> Option<i64> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// Read a single-use helper's answer: metadata, one picture of at most `side` pixels a side, then the end marker. Anything else is an
/// error. Returns the picture and the number the metadata has for `key` (0 without one).
fn read_replies<R: Read>(r: &mut R, side: u32, key: &str) -> Result<(Rgba, i64), String> {
    let (mut number, mut frame) = (0, None);
    for _ in 0..4 {
        let (ty, p) = read_msg(r).map_err(|e| format!("the helper stopped: {e}"))?;
        validate_reply(ty, &p, side, side)?;
        match ty {
            R_META => number = meta_value(&String::from_utf8_lossy(&p), key).unwrap_or(0),
            R_FRAME if frame.is_none() => {
                let (w, h) = (u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize, u32::from_le_bytes([p[4], p[5], p[6], p[7]]) as usize);
                frame = Some(Rgba { width: w, height: h, data: p[16..].to_vec() });
            }
            R_ERROR => return Err(String::from_utf8_lossy(&p).into_owned()),
            R_DONE => return frame.map(|picture| (picture, number)).ok_or_else(|| "the helper sent no picture".into()),
            _ => return Err("unexpected reply".into()),
        }
    }
    Err("the helper did not finish".into())
}

/// The video helper in `mode`, under the sandbox.
fn video_helper(mode: &[&str]) -> Result<Process, String> {
    let helper = helper_path().ok_or("video previews are not available")?;
    let mut cmd = sandboxed(&helper, &ffmpeg_rule(&helper));
    cmd.args(mode);
    Ok(cmd)
}

fn spawn(cmd: &mut Process, stderr: Stdio) -> Result<Child, String> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(stderr).spawn().map_err(|e| format!("cannot start the helper: {e}"))
}

fn too_big(media: &[u8]) -> bool {
    media.is_empty() || media.len() as u64 > MAX_MEDIA
}

/// What a single-use helper may take before it is killed.
pub(crate) struct Limits {
    pub time: Duration,
    /// Resident memory (KiB), looked at a few times a second.
    pub rss_kib: u64,
}

/// Decode a poster frame from `media` in a sandboxed helper process. Blocking: call from a worker thread.
pub fn poster(media: Arc<Vec<u8>>) -> Result<Poster, String> {
    if too_big(&media) {
        return Err("the video is too big to preview".into());
    }
    let (picture, ms) = run_once(&mut video_helper(&["poster", &POSTER_SIDE.to_string()])?, media, &Limits { time: TIMEOUT, rss_kib: MAX_RSS_KIB }, |r| read_replies(r, POSTER_SIDE, "duration_ms"), &|| false)?;
    Ok(Poster { picture, duration_ms: ms.clamp(0, 24 * 3600 * 1000) })
}

/// Start `cmd` (a single-use helper), give it `file` and wait within `limits` for what `read` makes of its answer (such as `read_replies`),
/// or until `cancelled` says that nobody wants it any more. If it had to be stopped, `read` still decides whether what came is worth something. The helper is gone when this returns. Blocking.
pub(crate) fn run_once<T: Send + 'static>(cmd: &mut Process, file: Arc<Vec<u8>>, limits: &Limits, read: impl FnOnce(&mut ChildStdout) -> Result<T, String> + Send + 'static, cancelled: &dyn Fn() -> bool) -> Result<T, String> {
    let mut child = spawn(cmd, Stdio::null())?;
    let (mut stdin, mut stdout) = (child.stdin.take().ok_or("no pipe")?, child.stdout.take().ok_or("no pipe")?);
    std::thread::spawn(move || {
        let _ = stdin.write_all(&(file.len() as u64).to_le_bytes()).and_then(|()| stdin.write_all(&file)); // a helper that exits early is reported by the reader
    });
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_hello(&mut stdout).and_then(|()| read(&mut stdout)));
    });
    // wait in short steps so memory can be watched: av_max_alloc limits one allocation, not the total
    let start = Instant::now();
    let mut result = loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(r) => break r,
            Err(RecvTimeoutError::Disconnected) => break Err("the helper stopped".into()),
            Err(RecvTimeoutError::Timeout) => {
                if cancelled() {
                    break Err("cancelled".into());
                }
                if start.elapsed() > limits.time {
                    break Err("it took too long to read".into());
                }
                if rss_kib(child.id()).is_some_and(|k| k > limits.rss_kib) {
                    break Err("it needs too much memory".into());
                }
            }
        }
    };
    let _ = child.kill(); // also the normal end: the helper is single-use
    let end = child.wait();
    if result.is_err() && !cancelled()
        && let Ok(Ok(some)) = rx.recv_timeout(Duration::from_secs(1))
    {
        result = Ok(some);
    }
    match end {
        Ok(e) if result.is_err() && e.code() == Some(EXIT_TOO_LARGE) => Err("it needs too much memory".into()),
        Ok(e) if result.is_err() && crate::helper::forbidden(e) => Err("the helper was stopped by its sandbox: please report this".into()),
        _ => result,
    }
}

// ---- playback ----

/// Frames and sound are asked of the helper at this size at most (the picture is enlarged on screen).
pub const PLAY_W: u32 = 960;
pub const PLAY_H: u32 = 540;
/// The video queue holds about this much pixel data: a bit under two seconds, enough for files that store a second of picture before
/// the matching second of sound.
const FRAME_QUEUE_BYTES: usize = 96 << 20;
/// A helper that says nothing for this long, while it owes us something, is killed. At work it says so twice a second, however long the work
/// takes.
const STALL: Duration = Duration::from_secs(15);

/// One decoded picture (already validated).
pub struct VFrame {
    /// Which seek this belongs to: pictures of an older seek are dropped.
    pub seq: u32,
    pub pts_ms: i64,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

pub enum Event {
    Meta { duration_ms: i64, has_audio: bool },
    /// The media ended (after the seek with this number).
    Eof(u32),
    /// Playback cannot go on; the helper is gone or about to be.
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// The newest seek number the app asked for; the reader drops everything from before its marker.
    want: AtomicU32,
    /// The app is not expecting anything (paused, or at the end): silence from the helper is fine.
    idle: AtomicBool,
    /// The app paused the helper: after a seek it owes one picture, then it may be silent again.
    paused: AtomicBool,
    /// The reader waits for room in a queue: silence from the helper is the app's own doing.
    blocked: AtomicBool,
    /// Milliseconds since `t0` of the last message (or command) that should make the helper answer.
    last_reply: AtomicU64,
    stop: AtomicBool,
}

impl Shared {
    /// The helper has something to do and nothing of ours holds it up.
    fn owes(&self) -> bool {
        !self.idle.load(Ordering::Relaxed) && !self.blocked.load(Ordering::Relaxed)
    }
}

/// A playing video: the helper process and the threads around it. Dropping it stops everything (the helper is killed and reaped).
pub struct Session {
    shared: Arc<Shared>,
    t0: Instant,
    cmd: Sender<Command>,
    kill: Sender<()>,
    pub frames: Receiver<VFrame>,
    pub events: Receiver<Event>,
    seq: u32,
}

impl Session {
    /// Start the helper on `media`, whose size the caller has checked. Sound goes into `ring` (if any; it must be at the rate the helper is asked for).
    /// `wake` is called whenever something new may be waiting (it must be cheap and never block).
    pub fn start(media: Media, ring: Option<(Arc<Mutex<Ring>>, u32)>, wake: impl Fn() + Send + Sync + 'static) -> Result<Session, String> {
        let (len, bytes, file) = match media {
            Media::Memory(b) => (b.len() as u64, b, Stdio::null()),
            Media::File(f) => (FROM_FILE, Arc::default(), f.into()),
        };
        let mut child = spawn(&mut video_helper(&["play"])?, file)?;
        let (mut stdin, stdout) = (child.stdin.take().ok_or("no pipe")?, child.stdout.take().ok_or("no pipe")?);
        let (shared, t0) = (Arc::new(Shared::default()), Instant::now());
        let (cmd, cmd_rx) = channel::<Command>();
        let (kill, kill_rx) = channel::<()>();
        let (ev_tx, events) = channel();
        let (frame_tx, frames) = sync_channel((FRAME_QUEUE_BYTES / (PLAY_W * PLAY_H * 4) as usize).clamp(4, 90));
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let audio_rate = ring.as_ref().map_or(0, |r| r.1);
        // writer: the media first, then the commands. The app never blocks on the pipe.
        std::thread::spawn(move || {
            if stdin.write_all(&len.to_le_bytes()).and_then(|()| stdin.write_all(&bytes)).is_err() {
                return;
            }
            drop(bytes);
            for c in cmd_rx {
                let (ty, p) = c.encode();
                if write_msg(&mut stdin, ty, &[&p]).is_err() || c == Command::Stop {
                    break;
                }
            }
        });
        let reader = Reader { sh: shared.clone(), t0, frames: frame_tx, events: ev_tx.clone(), kill: kill.clone(), ring: ring.map(|r| r.0), wake: wake.clone() };
        std::thread::spawn(move || reader.start(BufReader::with_capacity(1 << 20, stdout)));
        // watchdog: the only owner of the child. It ends it on request, on a stall, on too much memory, or when the helper is gone.
        let sh = shared.clone();
        std::thread::spawn(move || {
            let mut ticks = 0u32;
            let why = loop {
                match kill_rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break None,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if sh.stop.load(Ordering::Relaxed) || child.try_wait().ok().flatten().is_some() {
                    break None;
                }
                ticks += 1;
                let quiet = (t0.elapsed().as_millis() as u64).saturating_sub(sh.last_reply.load(Ordering::Relaxed));
                if sh.owes() && quiet > STALL.as_millis() as u64 {
                    break Some("The video player stopped responding.");
                }
                if ticks.is_multiple_of(4) && rss_kib(child.id()).is_some_and(|k| k > MAX_RSS_KIB) {
                    break Some("This video needs too much memory.");
                }
            };
            if let Some(w) = why {
                let _ = ev_tx.send(Event::Failed(w.into()));
                wake();
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        let s = Session { shared, t0, cmd, kill, frames, events, seq: 0 };
        s.touch();
        let _ = s.cmd.send(Command::Play { max_w: PLAY_W, max_h: PLAY_H, start_ms: 0, audio_rate });
        Ok(s)
    }

    fn touch(&self) {
        self.shared.last_reply.store(self.t0.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    /// Jump to `ms`; returns the seek's number. `exact: false` is for scrubbing: the nearest keyframe, quickly. `before_send` gets the
    /// number and must flush whatever the caller keeps of the old position (the sound ring): it runs before the helper is asked, so
    /// the new position's sound can never meet a ring that still wants the old generation.
    pub fn seek(&mut self, ms: i64, exact: bool, before_send: impl FnOnce(u32)) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.shared.want.store(self.seq, Ordering::SeqCst); // the reader must stop keeping old output at once
        self.shared.idle.store(false, Ordering::Relaxed); // a picture (at least) is owed now
        self.touch();
        before_send(self.seq);
        let _ = self.cmd.send(Command::Seek { ms, exact, seq: self.seq });
        self.seq
    }

    pub fn seq(&self) -> u32 {
        self.seq
    }

    /// The helper is still at work on what comes next (a long seek). That it does not hang is seen to here.
    pub fn working(&self) -> bool {
        self.shared.owes()
    }

    /// Pause or resume decoding. A paused helper is allowed to be silent.
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
        self.shared.idle.store(paused, Ordering::Relaxed);
        self.touch();
        let _ = self.cmd.send(if paused { Command::Pause } else { Command::Resume });
    }

    /// The media ended or is shown to the end: silence is expected.
    pub fn set_idle(&self, idle: bool) {
        self.shared.idle.store(idle, Ordering::Relaxed);
        self.touch();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.cmd.send(Command::Stop);
        let _ = self.kill.send(()); // the watchdog kills and reaps the helper; the reader and writer end with the pipes
    }
}

#[cfg(test)]
impl Session {
    /// Only the bookkeeping, and the commands it sends.
    pub fn without_helper() -> (Session, Receiver<Command>) {
        let (cmd, sent) = channel();
        (Session { shared: Arc::default(), t0: Instant::now(), cmd, kill: channel().0, frames: sync_channel(1).1, events: channel().1, seq: 0 }, sent)
    }

    /// As when the reader waits for room.
    pub fn block(&self) {
        self.shared.blocked.store(true, Ordering::Relaxed);
    }
}

/// The thread that reads, validates and sorts the helper's replies.
struct Reader {
    sh: Arc<Shared>,
    t0: Instant,
    frames: SyncSender<VFrame>,
    events: Sender<Event>,
    kill: Sender<()>,
    ring: Option<Arc<Mutex<Ring>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Reader {
    fn stopped(&self, seen: u32) -> bool {
        self.sh.stop.load(Ordering::Relaxed) || seen != self.sh.want.load(Ordering::SeqCst)
    }

    /// Wait for room in the frame queue, unless the frame goes stale (a seek) or the player closes. This is the backpressure: while
    /// we wait nothing is read, the pipe fills and the helper blocks in its write.
    fn push_frame(&self, seen: u32, mut f: VFrame) {
        loop {
            if self.stopped(seen) {
                break;
            }
            match self.frames.try_send(f) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => break,
                Err(TrySendError::Full(back)) => {
                    f = back;
                    self.sh.blocked.store(true, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(3));
                }
            }
        }
        self.sh.last_reply.store(self.t0.elapsed().as_millis() as u64, Ordering::Relaxed); // waiting for room was our doing, not the helper's silence
        self.sh.blocked.store(false, Ordering::Relaxed);
    }

    fn push_audio(&self, ring: &Mutex<Ring>, seen: u32, pts_ms: i64, mut rest: &[f32]) {
        while !rest.is_empty() && !self.stopped(seen) {
            let took = audio::lock(ring).push(seen, pts_ms, rest); // not inside the `match`: that would keep the lock while it sleeps
            match took {
                Push::Stale => break,
                Push::Took(n) => {
                    rest = &rest[n..];
                    if !rest.is_empty() {
                        self.sh.blocked.store(true, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(3));
                    }
                }
            }
        }
        self.sh.last_reply.store(self.t0.elapsed().as_millis() as u64, Ordering::Relaxed);
        self.sh.blocked.store(false, Ordering::Relaxed);
    }

    fn fail(&self, why: String) {
        let _ = self.events.send(Event::Failed(why));
        (self.wake)();
    }

    fn start<R: Read>(self, mut r: R) {
        match read_hello(&mut r) {
            Ok(()) => self.run(r),
            Err(e) => {
                self.fail(format!("The player does not work: {e}."));
                let _ = self.kill.send(());
            }
        }
    }

    fn run<R: Read>(self, mut r: R) {
        let mut seen = 0u32; // the newest seek marker read: output is current only when it equals `want`
        let mut got_meta = false;
        loop {
            let (ty, p) = match read_msg(&mut r) {
                Ok(m) => m,
                Err(e) => {
                    if !self.sh.stop.load(Ordering::Relaxed) {
                        self.fail(format!("The video helper stopped: {e}"));
                    }
                    break;
                }
            };
            self.sh.last_reply.store(self.t0.elapsed().as_millis() as u64, Ordering::Relaxed);
            if let Err(e) = validate_reply(ty, &p, PLAY_W, PLAY_H) {
                self.fail(format!("The video helper sent bad data: {e}"));
                break;
            }
            match ty {
                R_META if !got_meta => {
                    got_meta = true;
                    let text = String::from_utf8_lossy(&p);
                    let duration_ms = meta_value(&text, "duration_ms").unwrap_or(0).clamp(0, 24 * 3600 * 1000);
                    let has_audio = meta_value(&text, "has_audio") == Some(1);
                    let _ = self.events.send(Event::Meta { duration_ms, has_audio });
                }
                R_FRAME if got_meta => {
                    if seen == self.sh.want.load(Ordering::SeqCst) {
                        let (w, h) = (u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize, u32::from_le_bytes([p[4], p[5], p[6], p[7]]) as usize);
                        let pts_ms = i64::from_le_bytes([p[8], p[9], p[10], p[11], p[12], p[13], p[14], p[15]]);
                        let mut rgba = p;
                        rgba.drain(..16);
                        if self.sh.paused.load(Ordering::Relaxed) {
                            self.sh.idle.store(true, Ordering::Relaxed); // the picture a paused seek was owed
                        }
                        self.push_frame(seen, VFrame { seq: seen, pts_ms, w, h, rgba });
                    }
                }
                R_AUDIO if got_meta => {
                    if let (Some(ring), true) = (&self.ring, seen == self.sh.want.load(Ordering::SeqCst)) {
                        let pts_ms = i64::from_le_bytes([p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]);
                        let samples: Vec<f32> = p[8..].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
                        self.push_audio(ring, seen, pts_ms, &samples);
                    }
                }
                R_EOF if got_meta => {
                    if seen == self.sh.want.load(Ordering::SeqCst) {
                        self.sh.idle.store(true, Ordering::Relaxed);
                        let _ = self.events.send(Event::Eof(seen));
                    }
                }
                R_DONE if got_meta => {
                    if let Some(seq) = parse_marker(&p) {
                        if seq > self.sh.want.load(Ordering::SeqCst) {
                            self.fail("The video helper answered a seek that was never asked for.".into());
                            break;
                        }
                        seen = seq;
                    }
                }
                R_ERROR => {
                    // the text comes from the helper: label it, strip control characters, cut it short
                    let t: String = String::from_utf8_lossy(&p).chars().filter(|c| !c.is_control()).take(200).collect();
                    self.fail(format!("The video helper said: {t}"));
                    break;
                }
                _ => {
                    self.fail("The video helper sent a reply out of turn.".into());
                    break;
                }
            }
            // sound changes nothing on screen (the player looks at its clock itself), and a flood of empty end markers must not keep the window redrawing
            if !matches!(ty, R_DONE | R_AUDIO) {
                (self.wake)();
            }
        }
        let _ = self.kill.send(()); // whatever the reason, the helper is of no use now
        (self.wake)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(ty: u8, parts: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        write_msg(&mut v, ty, parts).unwrap();
        v
    }

    fn frame(w: u32, h: u32, extra: usize) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend(w.to_le_bytes());
        p.extend(h.to_le_bytes());
        p.extend(0i64.to_le_bytes());
        p.extend(vec![7u8; w as usize * h as usize * 4 + extra]);
        p
    }

    #[test]
    fn helpers_are_found_only_where_they_may_run() {
        assert!(beside("matterless-latex").is_some(), "built with the app on every system");
        let on = |os| ["matterless-latex", "matterless-pdf", "video-helper"].map(|name| may_run(name, os));
        assert_eq!([on("macos"), on("linux"), on("windows")], [[true; 3], [true, true, false], [true, false, false]]);
    }

    #[test]
    fn a_path_is_checked_only_where_it_becomes_profile_text() {
        // as `canonicalize` gives it on Windows: started as it is
        let path = r"\\?\C:\Program Files\matterless\matterless-latex.exe";
        let cmd = sandboxed(Path::new(path), "");
        let own = if cfg!(target_os = "macos") { cmd.get_args().last().unwrap() } else { cmd.get_program() };
        assert_eq!(own, path);
        assert!(quotable("/A b.app/Contents/MacOS/video-helper"));
        assert!([path, "/a\"b/c", "/a\nb/c"].iter().all(|p| !quotable(p)));
    }

    #[test]
    fn reads_a_good_answer() {
        let mut s = msg(R_META, &[b"duration_ms=3000\nwidth=4\nheight=2\n"]);
        s.extend(msg(R_FRAME, &[&frame(4, 2, 0)]));
        s.extend(msg(R_DONE, &[]));
        let (p, ms) = read_replies(&mut s.as_slice(), 640, "duration_ms").unwrap();
        assert_eq!((p.width, p.height, p.data.len(), ms), (4, 2, 32, 3000));
        assert_eq!(read_replies(&mut s.as_slice(), 640, "pages").unwrap().1, 0); // no such number
        assert!(read_replies(&mut s.as_slice(), 3, "pages").is_err()); // bigger than asked for
    }

    #[test]
    fn rejects_a_lying_helper() {
        for bad in [frame(4, 2, 1), frame(0, 2, 0), frame(MAX_SIDE + 1, 1, 0), vec![1, 2, 3]] {
            let s = msg(R_FRAME, &[&bad]);
            assert!(read_replies(&mut s.as_slice(), 640, "x").is_err());
        }
        assert!(read_replies(&mut msg(99, &[]).as_slice(), 640, "x").is_err()); // unknown type
        assert!(read_replies(&mut msg(R_DONE, &[]).as_slice(), 640, "x").is_err()); // finished without a picture
        assert!(read_replies(&mut [R_FRAME, 0xff, 0xff, 0xff, 0xff].as_slice(), 640, "x").is_err()); // huge announced length
        assert_eq!(read_replies(&mut msg(R_ERROR, &[b"nope"]).as_slice(), 640, "x").err().as_deref(), Some("nope"));
        let mut many = Vec::new();
        for _ in 0..6 {
            many.extend(msg(R_META, &[b"x=1"]));
        }
        assert!(read_replies(&mut many.as_slice(), 640, "x").is_err()); // never ends
    }

    #[test]
    #[cfg(unix)] // (the player runs nowhere else)
    fn a_media_file_can_only_be_read_and_has_no_name() {
        let Ok(Media::File(mut f)) = spool(|w| w.write_all(b"some media").map_err(|e| e.to_string())) else { panic!("no file") };
        let mut text = String::new();
        assert!(f.write_all(b"x").is_err() && f.read_to_string(&mut text).is_ok() && text == "some media");
        assert!(spool(|_| Err("the download failed".into())).is_err_and(|e| e == "the download failed"));
        assert_eq!(std::os::unix::fs::MetadataExt::nlink(&f.metadata().unwrap()), 0);
    }

    #[test]
    #[cfg(unix)]
    fn a_helper_that_hangs_or_dies_is_ended_and_reported() {
        let ask = |cmd: &mut Process, ms| run_once(cmd, Arc::new(vec![0; 1 << 20]), &Limits { time: Duration::from_millis(ms), rss_kib: u64::MAX }, |r| read_replies(r, 640, "pages"), &|| false).err().unwrap();
        let t = Instant::now();
        assert!(ask(Process::new("/bin/sleep").arg("60"), 300).contains("too long"));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(ask(Process::new("/bin/sh").args(["-c", "exit 5"]), 10_000), NOT_STARTED);
        assert!(ask(&mut Process::new("/no/such/helper"), 300).contains("cannot start"));
        // more memory than allowed: any process has more than 1 KiB
        let tight = Limits { time: Duration::from_secs(20), rss_kib: 1 };
        assert!(run_once(Process::new("/bin/sleep").arg("60"), Arc::new(vec![0]), &tight, |r| read_replies(r, 640, "pages"), &|| false).err().unwrap().contains("memory"));
        assert!(ask(Process::new("/bin/sh").args(["-c", &format!("exit {EXIT_TOO_LARGE}")]), 10_000).contains("too much memory"));
        // not the fault of the file, and `pdf::draw` does not say so
        assert!(ask(Process::new("/bin/sh").args(["-c", "kill -SYS $$"]), 10_000).starts_with("the helper was stopped by its sandbox"));
        // stopped in the middle: `read` had enough
        let hello = format!("printf '\\007\\{:03o}\\000\\000\\000{VERSION}x'; exec sleep 60", VERSION.len());
        let read = |r: &mut ChildStdout| {
            let mut v = vec![];
            r.read_to_end(&mut v).map_err(|e| e.to_string())?;
            Ok(v)
        };
        let short = Limits { time: Duration::from_millis(600), rss_kib: u64::MAX };
        assert_eq!(run_once(Process::new("/bin/sh").args(["-c", &hello]), Arc::new(vec![0]), &short, read, &|| false), Ok(b"x".to_vec()));
        // nobody waits for it any more
        let (t, limits) = (Instant::now(), Limits { time: Duration::from_secs(20), rss_kib: u64::MAX });
        assert_eq!(run_once(Process::new("/bin/sleep").arg("60"), Arc::new(vec![0]), &limits, |r| read_replies(r, 640, "pages"), &|| t.elapsed() > Duration::from_millis(300)).err().unwrap(), "cancelled");
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_sandboxed_program_gets_no_environment_and_no_files() {
        let run = |program: &str, arg: &[&str]| sandboxed(Path::new(program), "").args(arg).output().unwrap();
        let env = run("/usr/bin/env", &[]);
        assert!(env.status.success() && env.stdout.is_empty(), "{}", String::from_utf8_lossy(&env.stdout)); // (the tests themselves have HOME, PATH, ...)
        let cat = run("/bin/cat", &["/etc/hosts"]);
        assert!(!cat.status.success() && cat.stdout.is_empty() && std::fs::read("/etc/hosts").is_ok());
        assert!(run("/bin/cat", &["/System/Library/CoreServices/SystemVersion.plist"]).status.success()); // it did run
    }

    #[test]
    #[cfg(unix)] // the profile is only used on macOS and the test paths are Unix-style
    fn profile_has_no_write_or_network() {
        let app = std::env::temp_dir().join(format!("matterless-profile-{}", std::process::id()));
        let helper = app.join("MacOS/video-helper");
        let homebrew = ffmpeg_rule(&helper);
        std::fs::create_dir_all(app.join("Frameworks")).unwrap();
        let bundle = ffmpeg_rule(&helper);
        std::fs::remove_dir_all(&app).unwrap();
        assert!(homebrew.contains("/opt/homebrew") && bundle == format!("(allow file-read* (subpath \"{}/Frameworks\"))", app.display()));
        let base = include_str!("helper.sb");
        assert!(base.contains("\n(version 1)\n(deny default)\n"));
        // reading is all that is allowed, but for starting the helper itself and asking about the hardware
        let allowed: Vec<_> = [base, &homebrew, &bundle].iter().flat_map(|p| p.split("(allow ").skip(1)).map(|r| r.split([' ', '\n']).next().unwrap()).collect();
        assert_eq!(allowed, ["process-exec", "file-read*", "file-read-metadata", "sysctl-read", "file-read*", "file-read*"]);
    }

    /// Needs `cargo build -p video-helper` (and FFmpeg) first; run with --ignored.
    #[test]
    #[ignore]
    fn real_helper_makes_a_poster() {
        let media = std::fs::read(std::env::var("VIDEO_TEST_FILE").expect("set VIDEO_TEST_FILE")).unwrap();
        let p = poster(Arc::new(media)).unwrap();
        assert!(p.picture.width > 0 && p.duration_ms > 0);
        assert!(poster(Arc::new(vec![0u8; 1000])).is_err());
        assert!(poster(Arc::new(b"\x00\x00\x00\x18ftypmp42garbage".to_vec())).is_err());
    }

    // ---- the reader of a playing helper ----

    struct Rig {
        reader: Reader,
        frames: Receiver<VFrame>,
        events: Receiver<Event>,
        kill: Receiver<()>,
        ring: Arc<Mutex<Ring>>,
        sh: Arc<Shared>,
    }

    fn rig(frame_cap: usize) -> Rig {
        let sh = Arc::new(Shared::default());
        let (ftx, frames) = sync_channel(frame_cap);
        let (etx, events) = channel();
        let (ktx, kill) = channel();
        let ring = Arc::new(Mutex::new(Ring::new(1000)));
        let reader = Reader { sh: sh.clone(), t0: Instant::now(), frames: ftx, events: etx, kill: ktx, ring: Some(ring.clone()), wake: Arc::new(|| {}) };
        Rig { reader, frames, events, kill, ring, sh }
    }

    fn audio_msg(pts: i64, frames: usize) -> Vec<u8> {
        let mut p = pts.to_le_bytes().to_vec();
        p.extend(vec![0u8; frames * 8]);
        msg(R_AUDIO, &[&p])
    }

    const META: &[u8] = b"duration_ms=3000\nhas_audio=1\n";

    #[test]
    fn the_reader_sorts_a_good_stream() {
        let r = rig(4);
        let s = [msg(R_META, &[META]), msg(R_FRAME, &[&frame(4, 2, 0)]), audio_msg(40, 10), msg(R_EOF, &[]), msg(R_DONE, &[])].concat();
        r.reader.run(s.as_slice());
        assert!(matches!(r.events.try_recv(), Ok(Event::Meta { duration_ms: 3000, has_audio: true })));
        let f = r.frames.try_recv().unwrap();
        assert_eq!((f.seq, f.w, f.h, f.rgba.len()), (0, 4, 2, 32));
        assert_eq!(crate::audio::lock(&r.ring).buffered_frames(), 10);
        assert!(matches!(r.events.try_recv(), Ok(Event::Eof(0))));
        // the stream ended without a stop: that is reported, and the helper is told to go
        assert!(matches!(r.events.try_recv(), Ok(Event::Failed(_))));
        assert!(r.kill.try_recv().is_ok());
    }

    #[test]
    fn a_helper_of_another_version_is_refused_before_anything_it_says() {
        let r = rig(4);
        r.reader.start([msg(R_META, &[META]), msg(R_FRAME, &[&frame(4, 2, 0)])].concat().as_slice()); // as 0.5.0 began
        assert!(matches!(r.events.try_recv(), Ok(Event::Failed(m)) if m.contains("another version")));
        assert!(r.events.try_recv().is_err() && r.frames.try_recv().is_err() && r.kill.try_recv().is_ok());
        let r = rig(4);
        r.reader.start([msg(R_HELLO, &[VERSION.as_bytes()]), msg(R_META, &[META])].concat().as_slice());
        assert!(matches!(r.events.try_recv(), Ok(Event::Meta { .. })));
    }

    /// `VERSION` is each program's own: a release that raises only the app's would lose video and PDF pages.
    #[test]
    fn the_helpers_have_the_version_of_the_app() {
        for manifest in [include_str!("../video-helper/Cargo.toml"), include_str!("../pdf-helper/Cargo.toml")] {
            // by line: a Windows checkout ends them with \r\n
            assert!(manifest.lines().any(|l| l == format!("version = \"{VERSION}\"")), "{manifest}");
        }
    }

    #[test]
    fn output_from_before_a_seek_marker_is_dropped() {
        let r = rig(4);
        r.sh.want.store(1, Ordering::SeqCst); // the app has asked for seek 1
        let s = [
            msg(R_META, &[META]),
            msg(R_FRAME, &[&frame(2, 2, 0)]), // old position
            audio_msg(0, 10),
            msg(R_EOF, &[]),
            msg(R_DONE, &[&seek_marker(1)]),
            msg(R_FRAME, &[&frame(4, 2, 0)]), // new position
        ]
        .concat();
        r.reader.run(s.as_slice());
        let f = r.frames.try_recv().unwrap();
        assert_eq!((f.seq, f.w), (1, 4));
        assert!(r.frames.try_recv().is_err());
        assert_eq!(crate::audio::lock(&r.ring).buffered_frames(), 0);
        assert!(!r.events.try_iter().any(|e| matches!(e, Event::Eof(_))));
    }

    #[test]
    fn a_paused_helper_may_fall_silent_once_its_picture_is_in() {
        let r = rig(4);
        r.sh.paused.store(true, Ordering::Relaxed);
        let s = [msg(R_META, &[META]), msg(R_FRAME, &[&frame(4, 2, 0)])].concat();
        r.reader.run(s.as_slice());
        assert!(r.sh.idle.load(Ordering::Relaxed));
        let r = rig(4); // playing: silence is never fine
        let s = [msg(R_META, &[META]), msg(R_FRAME, &[&frame(4, 2, 0)])].concat();
        r.reader.run(s.as_slice());
        assert!(!r.sh.idle.load(Ordering::Relaxed));
    }

    #[test]
    fn a_marker_for_a_seek_never_asked_is_a_failure() {
        let r = rig(4);
        let s = [msg(R_META, &[META]), msg(R_DONE, &[&seek_marker(5)])].concat();
        r.reader.run(s.as_slice());
        assert!(r.events.try_iter().any(|e| matches!(e, Event::Failed(m) if m.contains("never asked"))));
    }

    #[test]
    fn bad_or_misplaced_replies_end_the_session() {
        let bad: Vec<Vec<u8>> = vec![
            msg(R_FRAME, &[&frame(4, 2, 0)]),                                           // a frame before the metadata
            [msg(R_META, &[META]), msg(R_META, &[META])].concat(),                      // metadata twice
            [msg(R_META, &[META]), msg(R_FRAME, &[&frame(4, 2, 3)])].concat(),          // length does not match
            [msg(R_META, &[META]), msg(R_FRAME, &[&frame(PLAY_W + 2, 2, 0)])].concat(), // bigger than asked for
            [msg(R_META, &[META]), audio_msg(0, 0)].concat(),                           // empty sound
            [msg(R_META, &[META]), msg(77, &[])].concat(),                              // unknown type
            [msg(R_META, &[META]), msg(R_ERROR, &[b"decoder fell over"])].concat(),
        ];
        for s in bad {
            let r = rig(4);
            r.reader.run(s.as_slice());
            assert!(r.events.try_iter().any(|e| matches!(e, Event::Failed(_))), "{s:?}");
            assert!(r.frames.try_recv().is_err());
        }
    }

    #[test]
    fn a_full_queue_blocks_the_reader_until_room_or_a_seek() {
        let r = rig(1);
        let s = [msg(R_META, &[META]), msg(R_FRAME, &[&frame(2, 2, 0)]), msg(R_FRAME, &[&frame(2, 2, 0)]), msg(R_FRAME, &[&frame(2, 2, 0)])].concat();
        let (sh, frames) = (r.sh.clone(), r.frames);
        let t = std::thread::spawn(move || r.reader.run(s.as_slice()));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!t.is_finished() && sh.blocked.load(Ordering::Relaxed)); // stuck behind the full queue
        assert!(frames.try_recv().is_ok()); // the consumer takes one: the reader moves on, and blocks again on the third
        std::thread::sleep(Duration::from_millis(100));
        assert!(!t.is_finished());
        sh.want.store(1, Ordering::SeqCst); // a seek makes what it holds stale: it lets go and reads on to the end
        t.join().unwrap();
    }

    #[test]
    fn a_full_ring_blocks_the_reader_and_closing_frees_it() {
        let r = rig(1);
        // the ring holds 8 s at 1 kHz = 8000 frames, so one big message does not fit
        let big = [msg(R_META, &[META]), audio_msg(0, MAX_AUDIO_FRAMES), audio_msg(0, 1000)].concat();
        let sh = r.sh.clone();
        let t = std::thread::spawn(move || r.reader.run(big.as_slice()));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!t.is_finished() && sh.blocked.load(Ordering::Relaxed));
        sh.stop.store(true, Ordering::SeqCst);
        t.join().unwrap();
    }

    /// The device takes sound from a full ring while the reader waits to add more: both must get on (the reader once slept with the lock).
    #[test]
    fn a_reader_waiting_for_room_leaves_the_ring_to_the_device() {
        let mut r = rig(1);
        let woken = Arc::new(AtomicU32::new(0));
        let w = woken.clone();
        r.reader.wake = Arc::new(move || _ = w.fetch_add(1, Ordering::Relaxed));
        let s = [msg(R_META, &[META]), audio_msg(0, MAX_AUDIO_FRAMES), audio_msg(0, MAX_AUDIO_FRAMES)].concat(); // four times what fits
        audio::lock(&r.ring).set_paused(false);
        let ring = r.ring.clone();
        let t = std::thread::spawn(move || r.reader.run(s.as_slice()));
        let (mut played, mut refused, mut looks, start) = (0, 0, 0, Instant::now());
        while played < 2 * MAX_AUDIO_FRAMES && start.elapsed() < Duration::from_secs(20) {
            looks += 1;
            match ring.try_lock() {
                Ok(mut g) => played += (0..200).map_while(|_| g.pop_frame()).count(),
                Err(_) => refused += 1,
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(played, 2 * MAX_AUDIO_FRAMES, "refused {refused} of {looks}");
        assert!(refused * 5 < looks, "the ring was taken {refused} of {looks} times");
        t.join().unwrap();
        assert_eq!(woken.load(Ordering::Relaxed), 3, "the metadata and the end (two), not the sound");
    }

    #[test]
    fn the_seek_number_the_session_reports_counts_up() {
        let (mut s, cmd_rx) = Session::without_helper();
        let mut flushed = vec![];
        assert_eq!((s.seek(1000, false, |q| flushed.push(q)), s.seek(2000, true, |q| flushed.push(q))), (1, 2));
        assert_eq!(flushed, [1, 2]);
        assert_eq!(s.shared.want.load(Ordering::SeqCst), 2);
        assert_eq!(cmd_rx.try_recv(), Ok(Command::Seek { ms: 1000, exact: false, seq: 1 }));
        assert_eq!(cmd_rx.try_recv(), Ok(Command::Seek { ms: 2000, exact: true, seq: 2 }));
        assert!(s.working());
        s.block(); // sound or pictures wait for the player: its own clock has to move
        assert!(!s.working());
        s.set_paused(true);
        assert!(s.shared.idle.load(Ordering::Relaxed));
        assert_eq!(cmd_rx.try_recv(), Ok(Command::Pause));
        s.seek(0, true, |_| {});
        assert!(!s.shared.idle.load(Ordering::Relaxed)); // a seek wakes a paused helper's duty to answer
        drop(s);
        assert_eq!(cmd_rx.try_recv(), Ok(Command::Seek { ms: 0, exact: true, seq: 3 }));
        assert_eq!(cmd_rx.try_recv(), Ok(Command::Stop));
    }

    /// Needs `cargo build -p video-helper` (and FFmpeg) first and a file with sound; run with --ignored.
    #[test]
    #[ignore]
    fn real_helper_plays_seeks_and_stops() {
        let path = std::env::var("VIDEO_TEST_FILE").expect("set VIDEO_TEST_FILE");
        plays_seeks_and_stops(Media::Memory(Arc::new(std::fs::read(&path).unwrap())));
        plays_seeks_and_stops(spool(|w| std::io::copy(&mut File::open(&path).unwrap(), w).map(drop).map_err(|e| e.to_string())).unwrap());
    }

    fn plays_seeks_and_stops(media: Media) {
        let ring = Arc::new(Mutex::new(Ring::new(48000)));
        let mut s = Session::start(media, Some((ring.clone(), 48000)), || {}).unwrap();
        let wait = |s: &Session, what: &str| match s.events.recv_timeout(Duration::from_secs(15)) {
            Ok(e) => e,
            Err(_) => panic!("no {what}"),
        };
        let Event::Meta { duration_ms, has_audio } = wait(&s, "metadata") else { panic!("metadata first") };
        assert!(duration_ms > 1000 && has_audio, "{duration_ms} {has_audio}");
        let next = |s: &Session| s.frames.recv_timeout(Duration::from_secs(15)).expect("a frame");
        let f = next(&s);
        assert!(f.seq == 0 && f.w <= PLAY_W as usize && f.h <= PLAY_H as usize && f.pts_ms <= 100, "{} {}x{}", f.pts_ms, f.w, f.h);
        // pictures come in time order
        let mut last = f.pts_ms;
        for _ in 0..30 {
            let f = next(&s);
            assert!(f.pts_ms > last);
            last = f.pts_ms;
        }
        let t = Instant::now();
        while audio::lock(&ring).buffered_frames() == 0 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(audio::lock(&ring).buffered_frames() > 0, "no sound arrived");
        // exact seek: nothing older than the target comes back, and nothing of the old position
        let target = duration_ms / 2;
        let seq = s.seek(target, true, |q| audio::lock(&ring).flush(q, target));
        let f = loop {
            let f = next(&s);
            if f.seq == seq {
                break f;
            }
        };
        assert!((target..target + 100).contains(&f.pts_ms), "first picture after seeking to {target} is at {}", f.pts_ms);
        // pause, seek while paused: still one picture to show
        s.set_paused(true);
        let seq = s.seek(1000, false, |q| audio::lock(&ring).flush(q, 1000));
        let f = loop {
            let f = next(&s);
            if f.seq == seq {
                break f;
            }
        };
        assert!(f.pts_ms <= 1000);
        // to the end
        s.set_paused(false);
        let seq = s.seek(duration_ms - 300, true, |q| audio::lock(&ring).flush(q, duration_ms - 300));
        let t = Instant::now();
        loop {
            while s.frames.try_recv().is_ok() {}
            match s.events.try_recv() {
                Ok(Event::Eof(q)) if q == seq => break,
                Ok(Event::Failed(e)) => panic!("{e}"),
                _ => {}
            }
            assert!(t.elapsed() < Duration::from_secs(15), "no end of stream");
            std::thread::sleep(Duration::from_millis(5));
        }
        // and again from the start after the end
        let seq = s.seek(0, true, |q| audio::lock(&ring).flush(q, 0));
        assert_eq!(loop { let f = next(&s); if f.seq == seq { break f; } }.pts_ms.max(0) / 100, 0);
        // closing kills the helper
        drop(s);
        std::thread::sleep(Duration::from_millis(800));
        let alive = Process::new("/usr/bin/pgrep").args(["-f", "video-helper play"]).output().unwrap();
        assert!(alive.stdout.is_empty(), "the helper is still running: {}", String::from_utf8_lossy(&alive.stdout));
    }

    /// Needs `cargo build -p video-helper` first and a folder of short sound files; run with --ignored.
    #[test]
    #[ignore]
    fn real_helper_plays_sound_files() {
        for f in std::fs::read_dir(std::env::var("AUDIO_TEST_DIR").expect("set AUDIO_TEST_DIR")).unwrap() {
            let f = f.unwrap().path();
            let ring = Arc::new(Mutex::new(Ring::new(48000)));
            let s = Session::start(Media::Memory(Arc::new(std::fs::read(&f).unwrap())), Some((ring.clone(), 48000)), || {}).unwrap();
            let mut meta = None;
            let end = loop {
                match s.events.recv_timeout(Duration::from_secs(15)).unwrap() {
                    Event::Meta { duration_ms, has_audio } => meta = Some((duration_ms, has_audio)),
                    Event::Eof(_) => break "played".to_string(),
                    Event::Failed(e) => break e,
                }
            };
            println!("{}: {end}, {meta:?}, {} ms of sound, {} pictures", f.file_name().unwrap().display(), audio::lock(&ring).buffered_frames() / 48, s.frames.try_iter().count());
        }
    }
}
