// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The worker side: the thread that does the REST calls, the signed-in `Session`, the media threads and `handle`, the one place a `Cmd` becomes work.

use crate::details::MemberAct;
use crate::history;
use crate::api::*;
use crate::mediathreads::*;
use crate::proto::{Cmd, Evt, Key};
use crate::scheduled::Op;
use crate::{admin, attach, bookmarks, priority, categories, channels::ChanAct, commands, complete, details, embeds, files, serverprefs, teams::{self, TeamAct}, threads};
use eframe::egui;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    error::Error,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Condvar, Mutex, OnceLock, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, SendError, Sender, SyncSender, TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

/// Events the user interface may be queued up to: more than a busy session ever has waiting.
pub(crate) const EVT_QUEUE: usize = 4096;

/// How often a sender looks for room in a full queue.
const FULL_LOOK: Duration = Duration::from_millis(50);
/// How long the live connection waits for room. Then it goes on without the event (the server drops a client that does not read), and the
/// window reads everything again once there is room, as after a lost connection.
pub(crate) const LIVE_WAIT: Duration = Duration::from_secs(2);

/// Live events that only refresh a hint (who is typing, one person's presence): safe to drop when the queue is full.
fn low_value(e: &Evt) -> bool {
    matches!(e, Evt::Typing(..)) || matches!(e, Evt::Statuses(v) if v.len() == 1)
}

#[derive(Clone)]
pub(crate) struct Out(pub(crate) SyncSender<Evt>, pub(crate) egui::Context, pub(crate) Option<Arc<AtomicBool>>);

impl Out {
    /// With a full queue the sender waits for room, so that a flood of answers slows it down instead of growing memory; typing and presence are
    /// dropped instead. No other answer is, or a button would stay busy and a message "Sending…": the window has asked for each of them, so
    /// there are only so many. The wait ends with the session, or when the window is gone.
    pub(crate) fn send(&self, e: Evt) {
        let wait = if low_value(&e) { Duration::ZERO } else { Duration::MAX };
        self.offer(e, wait);
    }

    /// `send` that waits at most `wait` for room; `false`: there was none, and the event is lost.
    pub(crate) fn offer(&self, mut e: Evt, wait: Duration) -> bool {
        let started = Instant::now();
        loop {
            if self.closed() {
                return true; // the session that asked has ended: a late answer must not reach the next one
            }
            self.1.request_repaint(); // first, and again while it waits: a full channel must never leave the user interface asleep
            match self.0.try_send(e) {
                Err(TrySendError::Full(_)) if started.elapsed() >= wait => return false,
                Err(TrySendError::Full(back)) => e = back,
                Ok(()) | Err(TrySendError::Disconnected(_)) => break,
            }
            thread::sleep(FULL_LOOK);
        }
        self.1.request_repaint(); // and after: an event that arrived while the window was drawing must still wake it
        true
    }

    /// The session that owns this channel has been signed out.
    pub(crate) fn closed(&self) -> bool {
        self.2.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed))
    }

    /// The same channel, but silent once `stop` is set (the session was signed out).
    pub(crate) fn gated(&self, stop: &Arc<AtomicBool>) -> Out {
        Out(self.0.clone(), self.1.clone(), Some(stop.clone()))
    }
}

/// How many slow calls run at once, how many of these threads are kept for what someone waits for, and how many calls may wait for a thread in
/// each lane. A full lane answers with an error instead of growing.
const POOL_THREADS: usize = 6;
const POOL_KEPT: usize = 2;
const POOL_QUEUE: usize = 256;

/// Whether someone waits for a job, or it only fills in or refreshes something: the first kind goes before all of the second.
#[derive(Clone, Copy)]
enum Lane {
    Asked,
    Rest,
}

/// One boxed job (the pool takes two per submission: the job and what to do if it panics).
type Task = Box<dyn FnOnce() + Send>;

/// A fixed set of threads fed by two bounded queues: the OS thread count is capped, a panic in a job costs that job only, and with one
/// thread the jobs of a lane run in the order they were submitted. The threads end when the pool is dropped (the app's own never is), after
/// the jobs that wait.
struct Pool {
    shared: Arc<(Mutex<Waiting>, Condvar)>,
    queue: usize,
}

struct Waiting {
    /// By `Lane`.
    jobs: [VecDeque<(Task, Task)>; 2],
    open: bool,
}

impl Pool {
    /// `kept` of the threads take only `Lane::Asked`.
    fn new(threads: usize, kept: usize, queue: usize) -> Pool {
        let shared = Arc::new((Mutex::new(Waiting { jobs: Default::default(), open: true }), Condvar::new()));
        for n in 0..threads {
            let (shared, lanes) = (shared.clone(), if n < kept { 1 } else { 2 });
            thread::spawn(move || {
                while let Some((run, on_panic)) = Self::next(&shared, lanes) {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err() {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(on_panic)); // (a failing report must not kill the thread either)
                    }
                }
            });
        }
        Pool { shared, queue }
    }

    /// Wait for a job of the first `lanes` lanes; None: the pool is gone.
    fn next((waiting, more): &(Mutex<Waiting>, Condvar), lanes: usize) -> Option<(Task, Task)> {
        let mut w = lock(waiting);
        loop {
            let job = w.jobs[..lanes].iter_mut().find_map(VecDeque::pop_front);
            if job.is_some() || !w.open {
                return job;
            }
            w = more.wait(w).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// `false`: the lane is full (the job was not taken).
    fn submit(&self, lane: Lane, run: Task, on_panic: Task) -> bool {
        let mut w = lock(&self.shared.0);
        let jobs = &mut w.jobs[lane as usize];
        let room = jobs.len() < self.queue;
        if room {
            jobs.push_back((run, on_panic));
            self.shared.1.notify_all(); // (one woken thread might be one that may not take it)
        }
        room
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        lock(&self.shared.0).open = false;
        self.shared.1.notify_all();
    }
}

/// What the user interface hears when a background job panics or is refused because the queue is full.
enum Fail {
    /// Best effort: nothing (a failed ping changes nothing on screen).
    Silent,
    /// The same event the job sends when its call fails, built from the reason: rollbacks, spinners and busy flags resolve as for any error.
    Evt(Box<dyn Fn(String) -> Evt + Send + Sync>),
}

/// `fail!(names; |e| Evt::X { names, .. })`: a `Fail::Evt` that owns clones of the (non-`Copy`) `names` the event needs, taken before the job
/// moves the originals.
macro_rules! fail {
    ($($v:ident),* ; |$e:ident| $ev:expr) => {{
        $(let $v = $v.clone();)*
        Fail::Evt(Box::new(move |$e: String| {
            $(let $v = $v.clone();)*
            $ev
        }))
    }};
}

const PANICKED: &str = "the request stopped unexpectedly";
const QUEUE_FULL: &str = "too many requests are waiting: try again in a moment";

/// Hand `run` to `pool`; a panic in it, or a full queue, is reported through `fail`.
fn submit(pool: &Pool, lane: Lane, out: &Out, fail: Fail, run: Task) {
    let out = out.clone();
    let report = Arc::new(move |why: &str| {
        if let Fail::Evt(f) = &fail {
            out.send(f(why.to_string()));
        }
    });
    let on_panic = report.clone();
    if !pool.submit(lane, run, Box::new(move || on_panic(PANICKED))) {
        report(QUEUE_FULL);
    }
}

/// Run `f(client, out)` in the background pool: for the calls that are user-triggered or slow, so the worker keeps serving the ordered
/// ones. `f` answers through `out` itself; `fail` says what is answered if it panics or the queue is full. A job still waiting when the
/// session is signed out is dropped unrun. A job that is refused with 401 reports that like any other failure and decides nothing about the
/// session: every request of a client tells `live_events` of it (`Client::refused`).
fn bg(s: &Session, out: &Out, fail: Fail, f: impl FnOnce(&Client, &Out) + Send + 'static) {
    bg_in(Lane::Asked, s, out, fail, f);
}

/// `bg` for what nobody waits for (names, presence, counts, lists read ahead): it never delays the others.
fn bg_rest(s: &Session, out: &Out, fail: Fail, f: impl FnOnce(&Client, &Out) + Send + 'static) {
    bg_in(Lane::Rest, s, out, fail, f);
}

fn bg_in(lane: Lane, s: &Session, out: &Out, fail: Fail, f: impl FnOnce(&Client, &Out) + Send + 'static) {
    let (c, out2) = (s.client.clone(), out.clone());
    let run = move || {
        if !out2.closed() {
            f(&c, &out2);
        }
    };
    submit(&s.pool, lane, out, fail, Box::new(run));
}

/// The app's own pool, for the few jobs that belong to no session (updates, spelling); each session has its own (`Session::pool`).
fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new(2, 0, POOL_QUEUE))
}

/// Work that needs no server, on the app's pool; the window is woken when it ends. With a full queue `f` is dropped unrun, at once.
#[cfg(any(all(unix, not(target_os = "macos")), test))] // (Linux spelling suggestions)
pub(crate) fn compute(ctx: egui::Context, f: impl FnOnce() + Send + 'static) {
    let failed = ctx.clone();
    let run = move || {
        f();
        ctx.request_repaint();
    };
    pool().submit(Lane::Asked, Box::new(run), Box::new(move || failed.request_repaint()));
}

/// The update check (spec 072) on the app's pool. It needs no `Client`, so it has no session token and is not dropped at sign-out; `out`
/// must be the app's own (ungated) channel. While one is already queued or running (started before a server switch) the answer is an error.
pub(crate) fn check_for_updates(out: &Out, manual: bool, seen: String) {
    let o = out.clone();
    let run = once(&UPDATE_CHECK, Box::new(move || {
        let result = crate::update::check(&seen);
        if matches!(result, Ok(Some(_))) {
            crate::update_install::probe(); // the banner asks whether this copy can install it
        }
        o.send(Evt::Update { manual, result })
    }));
    if let Some(run) = run {
        submit(pool(), Lane::Asked, out, fail!(; |e| Evt::Update { manual, result: Err(e) }), run);
    } else {
        out.send(Evt::Update { manual, result: Err("a check is already running".into()) });
    }
}
static UPDATE_CHECK: AtomicBool = AtomicBool::new(false);

/// Download and check an update on the app's pool; the answer carries `job`, which also cancels it.
pub(crate) fn install_update(out: &Out, offer: update_core::Offer, job: Arc<AtomicBool>) {
    let (o, flag) = (out.clone(), job.clone());
    let run = move || {
        let result = crate::update_install::prepare(&offer, &flag);
        o.send(Evt::UpdateStaged(flag, result));
    };
    submit(pool(), Lane::Asked, out, fail!(job; |e| Evt::UpdateStaged(job, Err(e))), Box::new(run));
}

/// `task`, unless one of the same kind (`kind`) is still queued or running; the kind is free again when the task ends, panics, is
/// skipped or is refused (its `Reset` is dropped).
fn once<K: Deref<Target = AtomicBool> + Send + 'static>(kind: K, task: Task) -> Option<Task> {
    struct Reset<K: Deref<Target = AtomicBool>>(K);
    impl<K: Deref<Target = AtomicBool>> Drop for Reset<K> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    if kind.swap(true, Ordering::SeqCst) {
        return None;
    }
    let reset = Reset(kind);
    Some(Box::new(move || {
        let _reset = reset;
        task();
    }))
}

/// `bg` for best-effort pings, dropped while one of the same kind is waiting, so a hung server cannot fill the queue with them.
/// shortcut: the newer ping is the one dropped; fine for typing and presence, which are sent again.
fn bg_once(kind: &Arc<AtomicBool>, s: &Session, out: &Out, f: impl FnOnce(&Client, &Out) + Send + 'static) {
    let (c, out2) = (s.client.clone(), out.clone());
    if let Some(run) = once(kind.clone(), Box::new(move || f(&c, &out2))) {
        bg_rest(s, out, Fail::Silent, move |_, _| run());
    }
}

/// What a session has on its way of the kinds that are held to one or two at a time.
#[derive(Default)]
struct Busy {
    typing: Arc<AtomicBool>,
    statuses: Arc<AtomicBool>,
    completions: Arc<AtomicUsize>,
    recent: Arc<Mutex<Recent>>,
}

/// The recent-emoji save: the newest payload (my id, the list), and whether a job is queued to send it.
#[derive(Default)]
struct Recent {
    pending: Option<(String, String)>,
    queued: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Frees the `queued` mark if the save job never finishes its loop (it panicked, was skipped at sign-out or was refused).
struct RecentDone(Arc<Mutex<Recent>>, bool);
impl RecentDone {
    fn disarm(&mut self) {
        self.1 = false; // (a method, so that the job's closure takes the whole value)
    }
}
impl Drop for RecentDone {
    fn drop(&mut self) {
        if self.1 {
            lock(&self.0).queued = false;
        }
    }
}

/// Start of the message shown for a rejected personal access token (also how a resume tells "rejected" from "network error").
const TOKEN_REJECTED: &str = "Token rejected";

struct Session {
    client: Client,
    stop: Arc<AtomicBool>,
    /// Signed in with a personal access token: it belongs to the user's account, so never log it out on the server.
    pat: bool,
    /// Pictures are fetched and decoded on their own threads (avatars on one, attached pictures on the other) so they never delay sends or
    /// reads, and a slow picture never holds up the avatars.
    media: Sender<Key>,
    media_pictures: Sender<Key>,
    /// Pictures straight from other sites: their own small pool, so a slow site never holds up avatars, attachments and emoji.
    media_direct: Sender<Key>,
    /// Videos are big downloads and slow decodes: their own thread, so pictures never wait behind them.
    media_video: Sender<Key>,
    /// Custom emoji pictures: small, and never queued behind big pictures.
    media_emoji: Sender<Key>,
    /// The video the player wants (it must not wait behind posters).
    play_video: Sender<crate::mediathreads::Play>,
    /// The last videos of both threads.
    videos: VideoCache,
    /// Pages of the PDF in the viewer.
    pdf: Sender<Option<crate::pdf::Job>>,
    /// Its own background threads and limits, so that a server that hangs delays nothing of the next one. The threads end with the session,
    /// once their last request does.
    pool: Pool,
    busy: Busy,
}

/// A session is asked like its client; `bg` also needs its pool.
impl Deref for Session {
    type Target = Client;
    fn deref(&self) -> &Client {
        &self.client
    }
}

/// What a sign-in ended with, before anything of it is shown.
struct SignedIn {
    client: Client,
    pat: bool,
    /// This sign-in made the session on the server: nobody else can use its token.
    fresh: bool,
    me: Me,
    teams: Vec<Team>,
    order: Option<String>,
    caps: priority::Caps,
}

impl SignedIn {
    /// Nobody waits for it any more: don't leave a live token on the server. A resumed one stays valid for the next start.
    fn give_up(self) {
        if self.fresh {
            let _ = self.client.logout();
        }
    }
}

/// The account, or the event that says why not.
type Answer = Result<SignedIn, Box<Evt>>;

/// A sign-in on its way (`begin`): its attempt, and where its answer arrives. Dropped: its thread cleans up after itself.
struct Signing(u64, Receiver<Answer>);

/// How often the worker looks for the answer of a sign-in between the commands.
const SIGNING_LOOK: Duration = Duration::from_millis(20);

pub(crate) fn worker(rx: Receiver<Cmd>, out: Out) {
    let (mut sess, mut signing) = (None, None::<Signing>);
    let ahead = RefCell::new(VecDeque::new()); // read while a message was being sent, and still to be done
    let ended = || {
        ahead.borrow_mut().extend(rx.try_iter());
        ahead.borrow().iter().any(|c| matches!(c, Cmd::Logout | Cmd::Abandon))
    };
    loop {
        let next = ahead.borrow_mut().pop_front();
        let cmd = match (next, &signing) {
            (Some(cmd), _) => Ok(cmd),
            (None, None) => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            (None, Some(_)) => rx.recv_timeout(SIGNING_LOOK),
        };
        // (when the window is gone, the one on its way is still finished)
        let answer = match (&signing, &cmd) {
            (Some(s), Err(RecvTimeoutError::Disconnected)) => s.1.recv().ok(),
            (Some(s), _) => s.1.try_recv().ok(),
            _ => None,
        };
        if let Some(answer) = answer
            && let Some(Signing(attempt, _)) = signing.take()
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| signed_in(answer, attempt, &mut sess, &out))).is_err()
        {
            out.send(Evt::Err(PANICKED.into()));
        }
        let cmd = match cmd {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match cmd {
            Cmd::Login { attempt, .. } | Cmd::LoginToken { attempt, .. } | Cmd::LoginSso { attempt, .. } | Cmd::Resume { attempt, .. } | Cmd::SsoOptions { attempt, .. } => {
                signing = Some(begin(cmd, attempt, &mut sess, &out));
                continue;
            }
            Cmd::Abandon => signing = None,
            // it must end on the server too, so it is waited for (the window has moved on)
            Cmd::Logout => {
                if let Some(Signing(_, answer)) = signing.take() && let Ok(Ok(a)) = answer.recv() {
                    install(a, &mut sess, &out);
                }
            }
            _ => {}
        }
        // what a panicking send needs to give its text back
        let send = if let Cmd::Send { channel, root, msg, send_id, .. } = &cmd { Some((channel.clone(), root.clone(), msg.clone(), *send_id)) } else { None };
        // and a panicking scheduled-message request its answer: only that releases the box
        let sched = if let Cmd::Sched(op) = &cmd { Some(op.failed(PANICKED)) } else { None };
        // a panic in any inline arm must not end the one ordered worker: report it (the user interface clears its busy flags on `Evt::Err`)
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(cmd, &mut sess, &out, &ended))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => out.send(Evt::Err(e.to_string())),
            Err(_) => match send {
                Some((channel, root, msg, send_id)) => out.send(Evt::SendFailed { channel, root, msg, error: PANICKED.to_string(), send_id }),
                None => out.send(sched.map_or_else(|| Evt::Err(PANICKED.to_string()), Evt::Sched)),
            },
        }
    }
}

/// The number of the newest sign-in attempt (set by the UI): an older one stops between its steps.
static LIVE_GEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_gen(g: u64) {
    LIVE_GEN.store(g, Ordering::Relaxed);
}

fn stale(attempt: u64) -> bool {
    LIVE_GEN.load(Ordering::Relaxed) > attempt
}

const CANCELLED: &str = "sign-in cancelled";

/// `logout`: also end the session on the server (not for one the user merely walked away from). The answer is why the server did not
/// confirm it: the token may then stay valid there until it expires.
fn stop_session(sess: &mut Option<Session>, logout: bool) -> Option<String> {
    let s = sess.take()?;
    s.stop.store(true, Ordering::Relaxed);
    if !logout || s.pat {
        return None;
    }
    s.client.logout().err().filter(|e| !is_unauthorized(e.as_ref())).map(|e| e.to_string()) // 401: already ended
}

/// Start a sign-in on a thread of its own, so that a server that hangs holds up neither the ordered commands nor the next attempt. The worker
/// alone sends its events (`signed_in`), after this marker, so they are never taken for those of another attempt.
fn begin(cmd: Cmd, attempt: u64, sess: &mut Option<Session>, out: &Out) -> Signing {
    out.send(Evt::Attempt(attempt));
    // a second login must not leave the first session's socket running
    if !matches!(cmd, Cmd::SsoOptions { .. }) && let Some(old) = sess.take() {
        old.stop.store(true, Ordering::Relaxed);
        thread::spawn(move || stop_session(&mut Some(old), true));
    }
    let (tx, rx) = sync_channel(0); // from hand to hand: an answer that nobody takes comes back here
    thread::spawn(move || {
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sign_in(cmd))).unwrap_or_else(|_| Err(Box::new(Evt::Err(PANICKED.into()))));
        if let Err(SendError(Ok(a))) = tx.send(answer) {
            a.give_up();
        }
    });
    Signing(attempt, rx)
}

/// The network part of a sign-in (or of the look at the sign-ins a server offers).
fn sign_in(cmd: Cmd) -> Answer {
    let shown = |e: Box<dyn Error>| Box::new(Evt::Err(e.to_string()));
    match cmd {
        Cmd::Login { url, user, pass, mfa, attempt } => Client::login(&url, &user, &pass, &mfa).and_then(|c| load(c, true, false, attempt)).map_err(shown),
        Cmd::LoginSso { url, code, attempt } => Client::login_desktop(&url, &code).and_then(|c| load(c, true, false, attempt)).map_err(shown),
        Cmd::LoginToken { url, token, attempt } => {
            let token = token.trim();
            if token.is_empty() {
                return Err(Box::new(Evt::Err("Enter your personal access token.".into())));
            }
            if token.chars().any(char::is_whitespace) {
                return Err(Box::new(Evt::Err("A token has no spaces or line breaks: check what you pasted.".into())));
            }
            Client::from_token(&url, token).and_then(|c| load(c, false, true, attempt)).map_err(shown)
        }
        Cmd::Resume { url, token, pat, attempt } => {
            let c = Client::from_token(&url, &token);
            c.as_ref().map_err(|e| e.to_string().into()).and_then(|c| load(c.clone(), false, pat, attempt)).map_err(|e| {
                let refused = is_unauthorized(e.as_ref()) || (pat && e.to_string().starts_with(TOKEN_REJECTED));
                // a gateway's 401 is no reason to forget the saved sign-in
                let expired = refused && c.is_ok_and(|c| c.session_refused() == Some(true));
                let error = if refused && !expired { "it, or a gateway in front of it, answered 401 without saying that your session is over".into() } else { e.to_string() };
                Box::new(Evt::ResumeFailed { url, pat, expired, unreachable: is_unreachable(e.as_ref()), error })
            })
        }
        Cmd::SsoOptions { url, .. } => Err(Box::new(Evt::SsoOptions(Client::public_config(&url).map(|(base, v)| (base, crate::sso::providers(&v))).map_err(|e| e.to_string())))),
        _ => unreachable!("not a sign-in"),
    }
}

/// Load the account. Fails on an expired token before anything is shown.
fn load(c: Client, fresh: bool, pat: bool, attempt: u64) -> Result<SignedIn, Box<dyn Error>> {
    let r = load_inner(&c, fresh, pat, attempt);
    // For a fresh login, don't leave a live token on the server when we could not finish signing in.
    // Never for a resumed token: a network blip must not destroy a session that is still valid.
    if r.is_err() && fresh {
        let _ = c.logout();
    }
    r
}

const NEEDS_MFA: &str = "This server requires multi-factor authentication and your account has none yet. Sign in to the server in your browser once to set it up, then sign in here with a code.";

fn load_inner(c: &Client, fresh: bool, pat: bool, attempt: u64) -> Result<SignedIn, Box<dyn Error>> {
    // between the steps: the user gave up or started another sign-in
    let go_on = || if stale(attempt) { Err(CANCELLED) } else { Ok(()) };
    let me = c.me().map_err(|e| -> Box<dyn Error> {
        if pat && is_unauthorized(e.as_ref()) {
            format!("{TOKEN_REJECTED}: it may be wrong or revoked, or your administrator may have turned personal access tokens off.").into()
        } else {
            e
        }
    })?;
    go_on()?;
    let teams = match c.teams() {
        Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(403))) => {
            go_on()?;
            return Err(if c.wants_mfa() { NEEDS_MFA.into() } else { e });
        }
        r => r?,
    };
    go_on()?;
    let order = c.teams_order().ok();
    let caps = c.caps();
    c.crt.store(caps.crt, Ordering::Relaxed); // before any channel request
    Ok(SignedIn { client: c.clone(), pat, fresh, me, teams, order, caps })
}

/// A sign-in has ended: show the account and start its session, or say why not.
fn signed_in(answer: Answer, attempt: u64, sess: &mut Option<Session>, out: &Out) {
    match answer {
        Ok(a) if stale(attempt) => drop(thread::spawn(move || a.give_up())),
        Ok(a) => install(a, sess, out),
        Err(e) => out.send(*e),
    }
}

/// Tell the window about the account, then start the live connection and the session's threads.
fn install(SignedIn { client: c, pat, me, teams, order, caps, .. }: SignedIn, sess: &mut Option<Session>, out: &Out) {
    out.send(Evt::Me(me));
    out.send(Evt::Teams(teams::order(teams, order.as_deref().unwrap_or_default())));
    out.send(Evt::TeamsOrderRead(order));
    out.send(Evt::Caps(caps));
    let stop = Arc::new(AtomicBool::new(false));
    let (c2, o2, s2) = (c.clone(), out.clone(), stop.clone());
    thread::spawn(move || live_events(c2, &o2, s2, SESSION_CHECK));
    out.send(Evt::Session { server: c.base().to_string(), token: c.token().to_string() });
    // Avatars are small and many; attached pictures are big and slow. Separate threads so a slow picture never holds up the avatars.
    let cache = VideoCache::default();
    let media = media_loop(&c, out, &stop, load_avatar);
    let media_pictures = media_loop(&c, out, &stop, load_picture);
    let media_direct = spawn_direct_pool(out.clone(), stop.clone());
    let video_cache = cache.clone();
    let media_video = media_loop(&c, out, &stop, move |c, out, key| load_poster(c, out, &video_cache, key));
    let media_emoji = media_loop(&c, out, &stop, load_emoji);
    let play_video = spawn_play_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let pdf = crate::pdf::spawn_thread(c.clone(), out.clone(), stop.clone());
    *sess = Some(Session { client: c, stop, pat, media, media_pictures, media_direct, media_video, media_emoji, play_video, videos: cache, pdf, pool: Pool::new(POOL_THREADS, POOL_KEPT, POOL_QUEUE), busy: Busy::default() });
}

/// When the server is asked if my session is over: at most this often after a hint, this often without one, and how long after a yes again.
pub(crate) const SESSION_CHECK: [Duration; 3] = [Duration::from_secs(30), Duration::from_secs(300), Duration::from_secs(30)];

/// The live connection of the server on screen, until `stop` is set or the server ends the session. Mattermost does not say so here: it leaves
/// an open connection silent and closes a new one without a word, so it is asked now and then, and soon after a hint (the connection
/// dropped, or it answered a request with 401). It must say so twice: it also does when its database fails.
pub(crate) fn live_events(c: Client, out: &Out, stop: Arc<AtomicBool>, [hinted, idle, again]: [Duration; 3]) {
    let gate = stop.clone();
    let mut checked = Instant::now(); // (signing in has just asked)
    // an event was lost: until the window knows, the later ones go too (they would make the gap look closed)
    let (lost, fails) = (Cell::new(false), Cell::new(0));
    let live = |e: Evt| {
        let low = low_value(&e);
        if !lost.get() && !out.offer(e, if low { Duration::ZERO } else { LIVE_WAIT }) {
            lost.set(!low);
        }
    };
    ws_loop(c.clone(), stop, |e| {
        if gate.load(Ordering::Relaxed) {
            return; // this session was stopped: its late events must not touch the next one
        }
        if lost.get() {
            let gap = [Evt::Retry(fails.get().max(1)), Evt::Resync, Evt::Retry(fails.get())];
            lost.set(!gap.into_iter().all(|e| out.offer(e, Duration::ZERO)));
        }
        let hint = match e {
            WsEvent::Retry(_) => Some(true),
            WsEvent::Tick => Some(c.refused.load(Ordering::Relaxed)),
            _ => None,
        };
        match e {
            WsEvent::Post(p, kind, data) => {
                let p = p.told_by(&data);
                if let Some(t) = teams::team_post(&p, &kind, data) {
                    live(Evt::TeamPost(t));
                }
                live(Evt::PostedLive(p, kind));
            }
            WsEvent::PostEdited(p) => live(Evt::PostEdited(*p)),
            WsEvent::Ephemeral(p) => live(Evt::Ephemeral(*p)),
            WsEvent::PostDeleted(id, root) => live(Evt::PostDeleted(id, root)),
            WsEvent::Reaction(add, r) => live(Evt::ReactionChanged(add, r)),
            WsEvent::Ack(add, a) => live(Evt::AckChanged(add, a)),
            WsEvent::BurnRead(id, who) => live(Evt::BurnRead(id, who)),
            WsEvent::BurnAllRead(id, at) => live(Evt::BurnAllRead(id, at)),
            WsEvent::Status(u, s, e) => live(Evt::Statuses(vec![(u, s, e)])),
            WsEvent::UserProps(u, c, me) => live(Evt::UserProps(u, c, me)),
            WsEvent::MemberMuted(c, u, p) => live(Evt::MemberMuted(c, u, p)),
            WsEvent::EmojiAdded(e) => live(Evt::EmojiLive(e)),
            WsEvent::Unread(c, at) => live(Evt::UnreadAt(c, at)),
            WsEvent::Prefs(list, deleted) => live(Evt::PrefsLive(list, deleted)),
            WsEvent::Typing(c, u) => live(Evt::Typing(c, u, Instant::now())),
            WsEvent::Dialog(r) => live(Evt::Dialog(r)),
            WsEvent::Threads => live(Evt::ThreadsStale),
            WsEvent::Scheduled => live(Evt::SchedStale),
            WsEvent::BurnOffered(on, secs) => live(Evt::BurnOffered(on, secs)),
            WsEvent::Bookmarks(c) => live(Evt::BookmarksStale(c)),
            WsEvent::Team(t) => live(Evt::TeamEvent(t)),
            WsEvent::ChannelChanged => live(Evt::ChannelsStale(None, None)),
            WsEvent::ChannelMember(u, t) => live(Evt::ChannelsStale(u, t)),
            WsEvent::Categories(t) => live(Evt::CatsStale(t)),
            WsEvent::Reconnected => live(Evt::Resync),
            WsEvent::Draft(deleted, d) => live(Evt::DraftLive(deleted, d)),
            WsEvent::AuthFailed => {} // perhaps a gateway's: the `Retry` after it asks
            WsEvent::Viewed | WsEvent::Socket(_) | WsEvent::Tick => {} // for the servers not on screen (`servers_live`)
            WsEvent::Connected => {
                fails.set(0);
                live(Evt::Retry(0));
            }
            WsEvent::Retry(n) => {
                fails.set(n);
                live(Evt::Retry(n));
            }
        }
        if hint.is_some_and(|h| checked.elapsed() >= if h { hinted } else { idle }) {
            // shortcut: asked on this thread, so live events wait: up to 5 s for a server that hangs, and 30 s more after a first yes. Move it to
            // a thread of its own if that is ever noticed.
            let mut over = c.session_refused();
            if over == Some(true) && pause(again, || gate.load(Ordering::Relaxed)) {
                over = c.session_refused();
            }
            checked = Instant::now();
            // set after asking, since the answer itself is no hint; not answered: ask again soon
            c.refused.store(over.is_none(), Ordering::Relaxed);
            // (the user may have signed out while this was asked)
            if over == Some(true) && !gate.swap(true, Ordering::Relaxed) {
                out.send(Evt::SessionEnded);
            }
        }
    })
}

/// Which commands run where. Inline on the one worker thread (so they happen in the order the user gave them, and a later page load
/// never overtakes the read mark or the send before it): `Send`, `EditPost`, `React`, `DeletePost`, `Deleted`, `Posts`, `Thread`, `ThreadPage`, `Read`,
/// `SetUnread` (after `Read`), `SetUnreadLast`, `ConvShow`, `Channels`, `Resolve`, `Locate`, `Dm`, `SetStatus`, `Join`, `Create`, `Leave`, `Archive`. Everything else is independent of
/// those and goes through `bg` or `bg_rest` (one-line arms), with its own result event, so a slow server never holds up a send; `Upload` has its own
/// thread, as does `SaveFile` (a big file would hold one of the pool's few threads; at most 3 uploads run at once, see `attach::Slot`). The
/// sign-ins never get here: `worker` hands them to `begin`.
///
/// `ThreadPage` stays in order like `Thread`: what it reads replaces the replies held, so it must not overtake my own reaction or reply. It is
/// one page per command, so a send waits for one page at most. `Older`, `Around` and `Newer` only add posts to those held.
///
/// `ended`: a sign-out waits behind this command.
fn handle(cmd: Cmd, sess: &mut Option<Session>, out: &Out, ended: &dyn Fn() -> bool) -> Result<(), Box<dyn Error>> {
    match cmd {
        Cmd::Logout => {
            if let Some(e) = stop_session(sess, true) {
                out.send(Evt::LogoutFailed(e));
            }
            return Ok(());
        }
        Cmd::Abandon => {
            stop_session(sess, false); // the saved token stays valid for the next start
            return Ok(());
        }
        // an upload asked for without a session still gets its answer, or its card would wait for ever
        Cmd::Upload { uid, attempt, .. } if sess.is_none() => {
            drop(attach::Slot);
            out.send(Evt::Uploaded { uid, attempt, result: Err("not signed in".into()) });
            return Ok(());
        }
        // a send asked for without a session still gets its answer, or its text and settings would never come back
        Cmd::Send { channel, root, msg, send_id, .. } if sess.is_none() => {
            out.send(Evt::SendFailed { channel, root, msg, error: "not signed in".into(), send_id });
            return Ok(());
        }
        Cmd::Sched(op) if sess.is_none() => {
            out.send(Evt::Sched(op.failed("not signed in")));
            return Ok(());
        }
        _ => {}
    }
    let session = sess.as_ref().ok_or("not logged in")?;
    let c = session;
    // everything below answers through a gate that closes at sign-out, so the answers of background threads that outlive the session
    // (uploads, presence, browsing...) are dropped instead of reaching the next sign-in
    let gated = out.gated(&session.stop);
    let out = &gated;
    let stop = session.stop.clone();
    match cmd {
        Cmd::Media(key) => {
            let queue = match key {
                Key::Avatar(_) | Key::TeamIcon(..) => &session.media,
                Key::Picture(ref id) if embeds::direct_target(id).is_some() => &session.media_direct,
                Key::Picture(_) | Key::Gif(_) => &session.media_pictures,
                Key::Video(_) => &session.media_video,
                Key::Emoji(_) => &session.media_emoji,
            };
            let _ = queue.send(key);
        }
        Cmd::PlayVideo { id, size, burn, closed } => {
            let _ = session.play_video.send(crate::mediathreads::Play { id, size, burn, closed });
        }
        Cmd::ForgetVideos(ids) => crate::mediathreads::forget_videos(&session.videos, ids),
        Cmd::Pdf(job) => {
            let _ = session.pdf.send(job);
        }
        Cmd::EditPost { id, message } => match c.edit_post(&id, &message) {
            Ok(p) => out.send(Evt::PostEdited(p)),
            Err(e) => out.send(Evt::EditFailed { id, message, error: e.to_string() }),
        },
        Cmd::React { reaction, add } => {
            let done = if add { c.add_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) } else { c.remove_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) };
            match done {
                Ok(()) => out.send(Evt::ReactionDone(reaction)),
                Err(e) => out.send(Evt::ReactionFailed { reaction, add, error: e.to_string() }),
            }
        }
        Cmd::Sched(Op::List { team }) => {
            bg(c, out, fail!(team; |e| Evt::Sched(Op::List { team }.failed(&e))), move |c, out| out.send(Evt::Sched(crate::scheduled::run(c, Op::List { team }))));
        }
        Cmd::Sched(op) => out.send(Evt::Sched(crate::scheduled::run(c, op))),
        Cmd::Remind { me, post, at } => out.send(Evt::Notice(crate::forward::reminder_status(c.remind(&me, &post, at).map_err(|e| e.to_string())))),
        Cmd::Ack { me, post, add } => {
            match c.ack(&me, &post, add) {
                Ok(()) => out.send(Evt::AckChanged(add, priority::Ack { user_id: me, post_id: post.clone(), acknowledged_at: 0 })),
                Err(e) => out.send(Evt::Notice(format!("Could not change your acknowledgement: {e}"))),
            }
            out.send(Evt::ActDone(post, "ack"));
        }
        Cmd::Reveal(id) => {
            match c.reveal(&id) {
                Ok((p, now)) => out.send(Evt::Revealed(Box::new(p), now)),
                Err(e) => out.send(Evt::Notice(format!("Could not open the message: {e}"))),
            }
            out.send(Evt::ActDone(id, "reveal"));
        }
        Cmd::MemberCount(channel) => {
            let ch = channel.clone();
            bg_rest(c, out, fail!(channel; |_e| Evt::BurnInfo { channel, members: 0, server_now: None }), move |c, out| {
                let (members, server_now) = c.member_count(&ch).unwrap_or((0, None));
                out.send(Evt::BurnInfo { channel: ch, members, server_now });
            });
        }
        Cmd::Burn(id) => {
            match c.burn(&id) {
                Ok(()) => out.send(Evt::PostDeleted(id.clone(), String::new())),
                Err(e) => out.send(Evt::Notice(format!("Could not burn or delete the message for everyone: {e}"))),
            }
            out.send(Evt::ActDone(id, "burn"));
        }
        Cmd::DeletePost(id) => match c.delete_post(&id) {
            Ok(()) => out.send(Evt::PostDeleted(id, String::new())),
            Err(e) => out.send(Evt::Err(format!("Could not delete the message: {e}"))),
        },
        Cmd::SetCrt(on) => c.crt.store(on, Ordering::Relaxed), // inline: before the `Channels` sent after it
        Cmd::Channels(t) => {
            out.send(Evt::Channels(t.clone(), c.channels(&t)?));
            out.send(Evt::Members(t.clone(), c.members(&t)?));
        }
        Cmd::Read(ch) => out.send(Evt::Viewed(ch.clone(), c.mark_read(&ch)?)),
        // inline, so it is ordered after the `Read` before it (a read mark must not overtake a mark as unread); own result event
        Cmd::SetUnread { me, id, channel } => {
            let result = c.set_unread(&me, &id).map_err(|e| e.to_string());
            out.send(Evt::UnreadResult { id, channel, result });
        }
        Cmd::SetUnreadLast { me, channel } => {
            let id = format!("last:{channel}");
            let result = c.posts(&channel).map_err(|e| e.to_string()).and_then(|p| p.last().map(|p| p.id.clone()).ok_or_else(|| "the channel has no messages".to_string())).and_then(|post| c.set_unread(&me, &post).map_err(|e| e.to_string()));
            out.send(Evt::UnreadResult { id, channel, result });
        }
        // inline like `SetUnread`, so a read mark sent before a "mark as unread" cannot land after it
        Cmd::ThreadRead { team, id, at } => {
            let error = c.thread_read(&team, &id, at).err().map(|e| e.to_string());
            out.send(Evt::ThreadDone { team, act: threads::Act::Read, id, error });
        }
        Cmd::ThreadUnread { team, id, post } => {
            let error = c.thread_unread(&team, &id, &post).err().map(|e| e.to_string());
            out.send(Evt::ThreadDone { team, act: threads::Act::Unread, id, error });
        }
        // inline too: closing and opening a conversation again must reach the server in that order
        Cmd::ConvShow { me, cat, name, show, seq } => {
            let error = c.put_preferences(&me, cat, &[(&name, if show { "true" } else { "false" })]).err().map(|e| e.to_string());
            out.send(Evt::ConvShow { name, show, seq, error });
        }
        Cmd::SetStatus(me, status) => {
            // not through `?`: a refused status must not reset the busy flags of a send or a page load that is in flight
            if let Err(e) = c.set_status(&me, &status) {
                out.send(Evt::StatusFailed(e.to_string()));
            }
        }
        Cmd::SetDnd(me, end) => {
            bg(c, out, fail!(; |e| Evt::StatusFailed(e)), move |c, out| {
                if let Err(e) = c.set_dnd(&me, end) {
                    out.send(Evt::StatusFailed(e.to_string()));
                }
            });
        }
        // a file upload is slow: its own thread, like `Upload`; the rest goes to the pool. Both always answer.
        Cmd::Bookmarks { channel, req } if req.uploads() => {
            let (c, out) = (c.client.clone(), out.clone());
            thread::spawn(move || {
                let work = || bookmarks::perform(&c, &channel, req);
                let ans = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| bookmarks::Ans::Wrote(Err("the upload stopped unexpectedly".into())));
                out.send(Evt::Bookmarks { channel, ans });
            });
        }
        Cmd::Bookmarks { channel, req } => {
            let list = matches!(req, bookmarks::Req::List);
            bg(c, out, fail!(channel; |e| Evt::Bookmarks { channel, ans: bookmarks::Ans::failed(list, e) }), move |c, out| {
                let ans = bookmarks::perform(c, &channel, req);
                out.send(Evt::Bookmarks { channel, ans });
            });
        }
        Cmd::Rights { user, team, channel } => {
            bg(c, out, fail!(user, channel; |e| Evt::Rights { user: user.clone(), channel: channel.clone(), result: Err(e) }), move |c, out| {
                let result = history::load_rights(c, &team, &channel);
                out.send(Evt::Rights { user, channel, result })
            });
        }
        Cmd::History { seq, post } => {
            bg(c, out, fail!(; |e| Evt::History { seq, result: Err(e) }), move |c, out| out.send(Evt::History { seq, result: history::load_versions(c, &post) }));
        }
        Cmd::AdminAccess(epoch) => {
            bg(c, out, fail!(; |e| Evt::AdminAccess { epoch, result: Err(e) }), move |c, out| out.send(Evt::AdminAccess { epoch, result: admin::load_access(c) }));
        }
        Cmd::AdminUsers { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminUsers { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminUsers { epoch, seq, result: admin::fetch_users(c, req) }));
        }
        Cmd::AdminMembers { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminMembers { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminMembers { epoch, seq, result: admin::fetch_members(c, req) }));
        }
        Cmd::AdminSpaceWrite { epoch, write } => {
            let (space, id) = (write.space, write.id.clone());
            bg(c, out, fail!(id; |e| Evt::AdminSpaceWrote { epoch, space, id, result: Err(e), fresh: None }), move |c, out| {
                let (result, fresh) = admin::write_space(c, *write);
                out.send(Evt::AdminSpaceWrote { epoch, space, id, result, fresh });
            });
        }
        Cmd::AdminUserWrite { epoch, write } => {
            let id = write.id.clone();
            bg(c, out, fail!(id; |e| Evt::AdminUserWrote { epoch, id, result: Err(e), detail: None }), move |c, out| {
                let (result, detail) = admin::write_user(c, *write);
                out.send(Evt::AdminUserWrote { epoch, id, result, detail });
            });
        }
        Cmd::AdminHooks { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminHooks { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminHooks { epoch, seq, result: admin::fetch_hooks(c, req) }));
        }
        Cmd::AdminAccounts { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminAccounts { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminAccounts { epoch, seq, result: admin::fetch_accounts(c, req) }));
        }
        Cmd::AdminOauth { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminOauth { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminOauth { epoch, seq, result: admin::fetch_oauth(c, req) }));
        }
        Cmd::AdminPlugins { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminPlugins { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminPlugins { epoch, seq, result: admin::fetch_plugins(c, req) }));
        }
        Cmd::AdminConfig { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminConfig { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminConfig { epoch, seq, result: admin::fetch_config(c, req) }));
        }
        Cmd::AdminStats { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminStats { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminStats { epoch, seq, result: admin::fetch_stats(c, req) }));
        }
        Cmd::AdminReports { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminReports { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminReports { epoch, seq, result: admin::fetch_reports(c, req, &|| out.closed()) }));
        }
        Cmd::AdminSchemes { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminSchemes { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminSchemes { epoch, seq, result: admin::fetch_schemes(c, req) }));
        }
        Cmd::AdminTeams { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminTeams { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminTeams { epoch, seq, result: admin::fetch_teams(c, req) }));
        }
        Cmd::AdminChannels { epoch, seq, req } => {
            bg(c, out, fail!(; |e| Evt::AdminChannels { epoch, seq, result: Err(e) }), move |c, out| out.send(Evt::AdminChannels { epoch, seq, result: admin::fetch_channels(c, req) }));
        }
        Cmd::SetCustom(body) => {
            // the PUT is the success signal; reading me again is a bonus
            bg(c, out, fail!(body; |e| Evt::CustomDone { result: Err(e), set: Some(body) }), move |c, out| out.send(Evt::CustomDone { result: c.set_custom(Some(body.clone())).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: Some(body) }));
        }
        Cmd::ClearCustom => {
            bg(c, out, fail!(; |e| Evt::CustomDone { result: Err(e), set: None }), move |c, out| out.send(Evt::CustomDone { result: c.set_custom(None).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: None }));
        }
        Cmd::MemberStatuses(ids) => {
            bg_rest(c, out, Fail::Silent, move |c, out| out.send(Evt::Statuses(c.statuses(&ids))));
        }
        Cmd::CustomStatuses(ids) => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(found) = c.users_by_ids(&ids) {
                    out.send(Evt::CustomStatuses(found.into_iter().map(|u| (u.id, u.custom_status)).collect()));
                }
            });
        }
        Cmd::Statuses(ids) => {
            // best effort, in the pool: a failure must neither show an error nor cancel a real action, nor wait behind an upload
            let many = ids.len() > 1;
            let poll = move |c: &Client, out: &Out| {
                let s = c.statuses(&ids);
                if !s.is_empty() {
                    out.send(Evt::Statuses(s));
                }
            };
            // only the big poll is coalesced; a refresh of one person (profile card, details) is never dropped for another
            if many {
                bg_once(&c.busy.statuses, c, out, poll);
            } else {
                bg_rest(c, out, Fail::Silent, poll);
            }
        }
        Cmd::Typing(ch, root) => {
            // best effort, and in the pool so a slow server cannot hold up real work
            bg_once(&c.busy.typing, c, out, move |c, _| {
                let _ = c.typing(&ch, &root);
            });
        }
        // in the pool (one request per pause in typing must not queue behind sends and page loads); a failure just shows no people
        Cmd::Search(q) => {
            bg(c, out, fail!(q; |_e| Evt::People(q, Vec::new())), move |c, out| {
                if let Ok(users) = c.search_users(&q) {
                    out.send(Evt::People(q, users));
                }
            });
        }
        // in the pool, best effort: a failure just leaves the local suggestions
        Cmd::Complete { seq, kind, team, channel, prefix } => {
            // at most 2 at once; a request over that fails at once (the next pause in typing asks for the newer word)
            struct Slot(Arc<AtomicUsize>);
            impl Drop for Slot {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let slot = Slot(c.busy.completions.clone()); // given to the job, so it is released whether the job runs, is skipped or is refused
            if slot.0.fetch_add(1, Ordering::SeqCst) >= 2 {
                out.send(Evt::Completed { seq, found: None });
                return Ok(());
            }
            bg(c, out, fail!(; |_e| Evt::Completed { seq, found: None }), move |c, out| {
                let _slot = slot;
                let people = |l: Vec<Me>| l.iter().filter_map(|u| complete::person_item(&u.username, &format!("{} {}", u.first_name, u.last_name))).collect::<Vec<_>>();
                let found = match kind {
                    complete::Kind::Mention => c.autocomplete_users(&team, &channel, &prefix).map(|(a, b)| (people(a), people(b))),
                    complete::Kind::Channel => c.autocomplete_channels(&team, &prefix).map(|l| (l.iter().filter_map(|ch| complete::channel_item(&ch.name, &ch.display_name)).collect(), Vec::new())),
                    _ => Ok(Default::default()),
                };
                out.send(Evt::Completed { seq, found: found.ok() });
            });
        }
        Cmd::SuggestPeople(prefix) => {
            bg(c, out, fail!(prefix; |_e| Evt::SuggestedPeople(prefix, Vec::new())), move |c, out| {
                let users = c.suggest_users(&prefix).unwrap_or_default();
                out.send(Evt::SuggestedPeople(prefix, users));
            });
        }
        // user-triggered and possibly slow: in the pool, with its own result event
        Cmd::SearchPosts { team, terms, all, page, tz_offset } => {
            bg(c, out, fail!(team, terms; |e| Evt::SearchResults { team, terms, all, page, result: Err(e) }), move |c, out| {
                let result = c.search_posts(if all { None } else { Some(&team) }, &terms, page, all, tz_offset).map_err(|e| e.to_string());
                out.send(Evt::SearchResults { team, terms, all, page, result });
            });
        }
        // pins and saves: user-triggered and possibly slow, so in the pool with their own failure events (a refusal must
        // never reset the busy flags of a send or a page load that is in flight)
        Cmd::Pin { id, pin } => {
            bg(c, out, fail!(id; |e| Evt::PinResult { id, pin, error: Some(e) }), move |c, out| {
                let error = c.pin_post(&id, pin).err().map(|e| e.to_string());
                out.send(Evt::PinResult { id, pin, error });
            });
        }
        Cmd::Flag { me, id, on } => {
            bg(c, out, fail!(id; |e| Evt::FlagResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_flag(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FlagResult { id, on, error });
            });
        }
        // a download can be big: its own thread (like `Upload`, so it never holds one of the pool's few threads); the user interface allows
        // 4 at once. The answer is always sent, even when the thread panics.
        Cmd::SaveFile { saving, name, dir, ask, life } => {
            let (c, out) = (c.client.clone(), out.clone());
            thread::spawn(move || {
                let work = || if ask { files::download_as(&c, &saving, &name, || out.1.request_repaint()) } else { files::download(&c, &saving, &name, dir.as_deref()) };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the download stopped unexpectedly".into()));
                out.send(Evt::Saved { saving, life, result });
            });
        }
        Cmd::ChannelFiles { team, channel, name, page, seq } => {
            bg(c, out, fail!(channel; |e| Evt::ChannelFiles { channel, page, seq, result: Err(e) }), move |c, out| {
                let result = c.channel_files(&team, &channel, &name, page).map_err(|e| e.to_string());
                out.send(Evt::ChannelFiles { channel, page, seq, result });
            });
        }
        Cmd::FileText { id, life } => {
            bg(c, out, fail!(id; |e| Evt::FileText { id, life, result: Err(e) }), move |c, out| {
                let result = c.file_bytes(&id, crate::preview::TEXT_MAX).map_err(|e| e.to_string()).and_then(|b| crate::preview::text_lines(&b));
                out.send(Evt::FileText { id, life, result });
            });
        }
        Cmd::PublicLink { id, life, seq } => {
            bg(c, out, fail!(; |e| Evt::PublicLink { life, seq, result: Err(e) }), move |c, out| {
                let result = c.public_link(&id).map_err(|e| e.to_string());
                out.send(Evt::PublicLink { life, seq, result });
            });
        }
        Cmd::PinnedList(channel) => {
            bg(c, out, fail!(channel; |e| Evt::PinnedList { channel, result: Err(e) }), move |c, out| {
                let result = c.pinned_posts(&channel).map_err(|e| e.to_string());
                out.send(Evt::PinnedList { channel, result });
            });
        }
        Cmd::SavedList { team, page } => {
            bg(c, out, fail!(team; |e| Evt::SavedList { team, page, result: Err(e) }), move |c, out| {
                let result = c.flagged_posts(&team, page).map_err(|e| e.to_string());
                out.send(Evt::SavedList { team, page, result });
            });
        }
        Cmd::CustomEmoji => {
            bg_rest(c, out, fail!(; |e| Evt::CustomEmoji(Err(e))), move |c, out| out.send(Evt::CustomEmoji(c.custom_emojis().map_err(|e| e.to_string()))));
        }
        // collapsed reply threads: like pins, in the pool with their own result events
        Cmd::ThreadsList { team, seq, before, unread } => {
            bg(c, out, fail!(team, before; |e| Evt::ThreadsList { team, seq, before, result: Err(e) }), move |c, out| {
                let result = c.threads_page(&team, &before, unread).map(|v| threads::parse(&v)).map_err(|e| e.to_string());
                out.send(Evt::ThreadsList { team, seq, before, result });
            });
        }
        Cmd::ThreadInfo { team, id } => {
            bg_rest(c, out, fail!(team, id; |_e| Evt::ThreadInfo { team, id, following: Some(false) }) /* a failed marker: not probed again in a loop */, move |c, out| {
                let following = match c.thread_info(&team, &id) {
                    // the server answers only for a thread I follow (its answer has no flag saying so), else 404
                    Ok(_) => Some(true),
                    Err(e) if crate::api::status(&e.to_string()) == Some(404) => Some(false),
                    Err(_) => None,
                };
                out.send(Evt::ThreadInfo { team, id, following });
            });
        }
        Cmd::ThreadFollow { team, id, on } => {
            bg(c, out, fail!(team, id; |e| Evt::ThreadDone { team, act: threads::Act::Follow(on), id, error: Some(e) }), move |c, out| {
                let error = c.thread_follow(&team, &id, on).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::Follow(on), id, error });
            });
        }
        Cmd::ThreadsReadAll(team) => {
            bg(c, out, fail!(team; |e| Evt::ThreadDone { team, act: threads::Act::ReadAll, id: String::new(), error: Some(e) }), move |c, out| {
                let error = c.threads_read_all(&team).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::ReadAll, id: String::new(), error });
            });
        }
        Cmd::Recent => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(l) = c.recent_emojis() {
                    out.send(Evt::Recent(l));
                }
            });
        }
        Cmd::SaveRecent(me, json) => {
            // latest wins: the newest list replaces one still waiting, and nothing is dropped (the save at exit included)
            let recent = c.busy.recent.clone();
            let first = {
                let mut r = lock(&recent);
                r.pending = Some((me, json));
                !std::mem::replace(&mut r.queued, true)
            };
            if first {
                let mut done = RecentDone(recent.clone(), true);
                bg_rest(c, out, Fail::Silent, move |c, _| loop {
                    let mut r = lock(&recent);
                    let Some((me, json)) = r.pending.take() else {
                        r.queued = false; // decided under the lock, so a save stored now starts a new job
                        done.disarm();
                        return;
                    };
                    drop(r);
                    let _ = c.save_recent_emojis(&me, &json); // a missed save only means the web app does not see it
                });
            }
        }
        // favorites and mute: like pins, in the pool with their own failure events
        Cmd::Favorite { me, id, on } => {
            bg(c, out, fail!(id; |e| Evt::FavoriteResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_favorite(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FavoriteResult { id, on, error });
            });
        }
        Cmd::Mute { id, on } => {
            bg(c, out, fail!(id; |e| Evt::MuteResult { id, on, error: Some(e) }), move |c, out| {
                let error = c.set_muted(&id, on).err().map(|e| e.to_string());
                out.send(Evt::MuteResult { id, on, error });
            });
        }
        Cmd::DraftsFetch(team) => {
            bg(c, out, fail!(team; |e| Evt::DraftsFetched { team, result: Err(e) }), move |c, out| {
                // without the setting it is not known what a missing draft means: then no list either (asked again later)
                let result = c.burn_offered().ok_or_else(|| "the server's settings could not be read".to_string()).and_then(|(on, secs)| {
                    out.send(Evt::BurnOffered(on, secs));
                    c.drafts(&team).map_err(|e| e.to_string())
                });
                out.send(Evt::DraftsFetched { team, result });
            });
        }
        Cmd::DraftSave { key, channel, root, draft } => {
            let (k, sent) = (key.clone(), draft.clone());
            bg(c, out, fail!(k, sent; |e| Evt::DraftSaved { key: k, sent, result: Err(e) }), move |c, out| {
                let result = c.save_draft(&channel, &root, draft.as_ref()).map_err(|e| e.to_string());
                out.send(Evt::DraftSaved { key, sent: draft, result });
            });
        }
        Cmd::NotifyProps { id, body, prev } => {
            bg(c, out, fail!(id, prev; |e| Evt::NotifyResult { id, prev, error: Some(e) }), move |c, out| {
                let error = c.set_notify_props(&id, &body).err().map(|e| e.to_string());
                out.send(Evt::NotifyResult { id, prev, error });
            });
        }
        Cmd::NotifyLoad(id) => {
            bg(c, out, fail!(id; |e| Evt::NotifyLoaded { result: Err(e), id }), move |c, out| out.send(Evt::NotifyLoaded { result: c.my_notify_props(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::Cats { me, team, life } => {
            bg(c, out, fail!(team; |e| Evt::Cats { team, life, result: Err(e) }), move |c, out| {
                let result = categories::list_request(&me, &team).and_then(|p| c.category_request("GET", &p, None).map_err(|e| e.to_string())).map(|v| categories::parse_all(&v));
                out.send(Evt::Cats { team, life, result });
            });
        }
        Cmd::CatWrite { me, team, op, life } => {
            bg(c, out, fail!(team; |e| Evt::CatDone { team, life, error: Some(e) }), move |c, out| {
                let error = op.request(&me, &team).and_then(|(m, p, b)| c.category_request(m, &p, b).map(|_| ()).map_err(|e| e.to_string())).err();
                out.send(Evt::CatDone { team, life, error });
            });
        }
        Cmd::Favs => {
            bg(c, out, fail!(; |e| Evt::Favs(Err(e))), move |c, out| out.send(Evt::Favs(c.favorite_ids().map_err(|e| e.to_string()))));
        }
        Cmd::Resolve(id) => out.send(Evt::Resolved { result: c.post_by_id(&id).map_err(|e| e.to_string()), post: id }),
        Cmd::Locate { team, link } => out.send(Evt::Located { result: c.locate(&team, &link).map_err(|e| e.to_string()), link }),
        Cmd::Prefs => {
            bg(c, out, fail!(; |e| Evt::Prefs(Err(e))), move |c, out| out.send(Evt::Prefs(c.preferences().map_err(|e| e.to_string()))));
        }
        Cmd::PrefsPut { me, cat, items } => {
            bg(c, out, fail!(items; |e| Evt::PrefsPut { cat, items, error: Some(e) }), move |c, out| {
                let error = c.put_preferences(&me, cat, &items.iter().map(|i| (i.name, i.value.as_str())).collect::<Vec<_>>()).err().map(|e| e.to_string());
                out.send(Evt::PrefsPut { cat, items, error });
            });
        }
        Cmd::NotifyPatch { key, value, epoch } => {
            // the server replaces the whole map of notification settings, so change one key of the fresh copy (another device may have changed the rest)
            bg(c, out, fail!(; |e| Evt::NotifyPatched { epoch, result: Err(e) }), move |c, out| {
                let r = c.me().map_err(|e| e.to_string()).and_then(|m| serverprefs::account_body(&m, &key, &value).ok_or_else(|| "the server did not give your current notification settings".to_string())).and_then(|body| c.patch_me(body).map_err(|e| e.to_string()));
                out.send(Evt::NotifyPatched { epoch, result: r });
            });
        }
        // inline: before the lists that are judged by it; without an answer the old settings stay
        Cmd::MyProps => {
            if let Ok(m) = c.me() {
                out.send(Evt::UserProps(m.id.clone(), m.custom_status.clone(), Some(Box::new(m))));
            }
        }
        Cmd::Away(seq) => {
            bg_rest(c, out, fail!(; |_e| Evt::Away(seq, None)), move |c, out| out.send(Evt::Away(seq, c.away().ok())));
        }
        Cmd::Flags => {
            bg(c, out, fail!(; |e| Evt::Flags(Err(e))), move |c, out| out.send(Evt::Flags(c.flagged_ids().map_err(|e| e.to_string()))));
        }
        Cmd::Dm(id) => out.send(Evt::Dm(c.direct(&id)?)),
        Cmd::DmSearch { team, term, seq } => {
            bg(c, out, fail!(; |e| Evt::DmPeople { seq, result: Err(e) }), move |c, out| out.send(Evt::DmPeople { seq, result: c.search_people(&team, &term).map_err(|e| e.to_string()) }));
        }
        Cmd::DmOpen { ids, seq } => {
            bg(c, out, fail!(; |e| Evt::DmDone { seq, result: Err(e) }), move |c, out| {
                let result = if let [one] = ids.as_slice() { c.direct(one) } else { c.group_channel(&ids) };
                out.send(Evt::DmDone { seq, result: result.map_err(|e| e.to_string()) });
            });
        }
        // the three profile requests are in the pool and report failure by their own events: they never touch the busy flags
        Cmd::Profile(id) => {
            bg(c, out, fail!(id; |e| Evt::Profile { result: Err(e), id }), move |c, out| out.send(Evt::Profile { result: c.user(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::Security(seq, req) => {
            let kind = std::mem::discriminant(&req);
            bg(c, out, fail!(; |e| Evt::Security(seq, crate::security::Req::failed(kind, e))), move |c, out| out.send(Evt::Security(seq, crate::security::perform(c, req))));
        }
        Cmd::ProfileSeen(id) => {
            bg(c, out, Fail::Silent, move |c, out| {
                if let Ok(at) = c.last_activity(&id) {
                    out.send(Evt::ProfileSeen { id, at });
                }
            });
        }
        Cmd::MayAddTo(team) => {
            bg(c, out, fail!(team; |e| Evt::MayAddTo(team, Err(e))), move |c, out| {
                let result = crate::profile::load_may_add(c, &team);
                out.send(Evt::MayAddTo(team, result));
            });
        }
        Cmd::Direct(id) => {
            bg(c, out, fail!(id; |e| Evt::ProfileDmFailed { id, error: e }), move |c, out| match c.direct(&id) {
                Ok(ch) => out.send(Evt::Dm(ch)),
                Err(e) => out.send(Evt::ProfileDmFailed { id, error: e.to_string() }),
            });
        }
        Cmd::PatchMe(body) => {
            bg(c, out, fail!(; |e| Evt::MyProfile(Err(e))), move |c, out| out.send(Evt::MyProfile(c.patch_me(body).map_err(|e| e.to_string()))));
        }
        Cmd::EmojiAdd { me, name, path } => {
            bg(c, out, fail!(; |e| Evt::EmojiAdded(Err((e, false)))), move |c, out| {
                let done = crate::emoji_admin::read_image(&path).map_err(|e| (e, false)).and_then(|(bytes, ext)| c.create_emoji(&me, &name, ext, &bytes).map_err(|e| (e.to_string(), crate::api::may_have_happened(e.as_ref()))));
                out.send(Evt::EmojiAdded(done));
            });
        }
        Cmd::EmojiDelete(id) => {
            let failed = id.clone();
            bg(c, out, fail!(; |e| Evt::EmojiDeleted(failed.clone(), Err((e, false)))), move |c, out| {
                let done = match c.delete_emoji(&id) {
                    Err(e) if crate::api::status(&e.to_string()) == Some(404) => Ok(()), // someone else deleted it: the row goes
                    r => r.map_err(|e| (e.to_string(), crate::api::may_have_happened(e.as_ref()))),
                };
                out.send(Evt::EmojiDeleted(id, done));
            });
        }
        Cmd::SetPicture(me, path) => {
            bg(c, out, fail!(; |e| Evt::PictureSet(Err(e))), move |c, out| {
                let done = crate::profile::read_picture(&path).and_then(|bytes| c.set_picture(&me, &bytes).map_err(|e| e.to_string()));
                out.send(Evt::PictureSet(done));
            });
        }
        Cmd::TeamUnread => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(v) = c.team_unread() {
                    out.send(Evt::TeamUnread(teams::parse_unread(&v, c.crt())));
                }
            });
        }
        Cmd::TeamMuted(team) => {
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(list) = c.members(&team) {
                    out.send(Evt::TeamMuted(team, list.into_iter().filter(crate::api::Member::muted).map(|m| m.channel_id).collect()));
                }
            });
        }
        // on the ordered thread: the last move wins. Never `?`: a failure here says nothing about a send or a page load in flight
        Cmd::TeamsOrder { me, order } => {
            let error = c.put_preferences(&me, "teams_order", &[("", &order)]).err().map(|e| e.to_string());
            out.send(Evt::TeamsOrderSaved { order, error });
        }
        Cmd::TeamsRefresh => {
            bg(c, out, fail!(; |e| Evt::TeamsFailed(e)), move |c, out| match c.teams() {
                Ok(t) => {
                    let (order, note) = match c.teams_order() {
                        Ok(o) => {
                            out.send(Evt::TeamsOrderRead(Some(o.clone())));
                            (o, None)
                        }
                        Err(e) => {
                            out.send(Evt::TeamsOrderRead(None));
                            (String::new(), Some(format!("Could not read your team order ({e}): teams are sorted by name.")))
                        }
                    };
                    out.send(Evt::TeamsNow(teams::order(t, &order), note));
                }
                Err(e) => out.send(Evt::TeamsFailed(e.to_string())),
            });
        }
        Cmd::BrowseTeams => {
            bg(c, out, fail!(; |e| Evt::TeamBrowse(Err(e))), move |c, out| out.send(Evt::TeamBrowse(c.teams_pages().map(|p| teams::join_rows(&p)).map_err(|e| e.to_string()))));
        }
        Cmd::JoinTeam { team, user } => {
            bg(c, out, fail!(team; |e| Evt::TeamDone { act: TeamAct::Join, team, result: Err(e) }), move |c, out| {
                let result = c.join_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Join, team, result });
            });
        }
        Cmd::JoinInvite { code } => {
            bg(c, out, fail!(; |e| Evt::TeamDone { act: TeamAct::JoinInvite, team: String::new(), result: Err(e) }), move |c, out| {
                let (team, result) = match c.join_invite(&code) {
                    Ok(t) => (t, Ok(())),
                    Err(e) => (String::new(), Err(e.to_string())),
                };
                out.send(Evt::TeamDone { act: TeamAct::JoinInvite, team, result });
            });
        }
        Cmd::LeaveTeam { team, user } => {
            bg(c, out, fail!(team; |e| Evt::TeamDone { act: TeamAct::Leave, team, result: Err(e) }), move |c, out| {
                let result = c.leave_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Leave, team, result });
            });
        }
        Cmd::TeamReq { seq, team, req } => {
            bg(c, out, fail!(team, req; |e| Evt::TeamAns { seq, team, req, result: Err(e) }), move |c, out| {
                let result = crate::teamdlg::run(c, &team, &req);
                out.send(Evt::TeamAns { seq, team, req, result });
            });
        }
        Cmd::BrowseChannels { team, term, page, seq } => {
            // one request per job, in the pool (not on the worker, which keeps serving everything else); a job still queued when a newer
            // request (new filter, reopened window) arrives is skipped
            static LATEST: AtomicU64 = AtomicU64::new(0);
            LATEST.fetch_max(seq, Ordering::SeqCst); // (after a server switch the old worker may still come by with a lower number)
            bg(c, out, fail!(team, term; |e| Evt::Browse { team, term, page, seq, result: Err(e) }), move |c, out| {
                if LATEST.load(Ordering::SeqCst) != seq {
                    return;
                }
                let result = c.browse_channels(&team, &term, page).map_err(|e| e.to_string());
                out.send(Evt::Browse { team, term, page, seq, result });
            });
        }
        Cmd::ChanCounts { win, ids } => {
            // best effort: without an answer (an older server, no permission) the rows just show no count
            bg_rest(c, out, fail!(; |_e| Evt::ChanCounts { win, counts: Vec::new() }), move |c, out| {
                out.send(Evt::ChanCounts { win, counts: c.channel_counts(&ids).unwrap_or_default() });
            });
        }
        Cmd::Join { team, id } => {
            let result = c.join_channel(&id).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Join, id, result });
        }
        Cmd::CreateChannel { team, name, display, purpose, private } => {
            let result = c.create_channel(&team, &name, &display, &purpose, private).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Create, id: String::new(), result });
        }
        Cmd::Leave { team, id } => {
            let result = c.leave_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Leave, id, result });
        }
        Cmd::Archive { team, id } => {
            let result = c.archive_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Archive, id, result });
        }
        // channel details: user-triggered, in the pool with their own failure events
        Cmd::Details { id, seq, pages, known } => {
            bg(c, out, fail!(id; |e| Evt::Details { id, seq, result: Err(e) }), move |c, out| {
                let result = details::load(c, &id, pages, known);
                out.send(Evt::Details { id, seq, result });
            });
        }
        Cmd::Patch { id, win, body } => {
            bg(c, out, fail!(id; |e| Evt::Patched { id, win, result: Err(e) }), move |c, out| {
                let result = c.patch_channel(&id, body).map_err(|e| e.to_string());
                out.send(Evt::Patched { id, win, result });
            });
        }
        Cmd::Privacy { id, win, private } => {
            bg(c, out, fail!(id; |e| Evt::Converted { id, win, result: Err(e) }), move |c, out| {
                let result = c.convert_channel(&id, private).map_err(|e| e.to_string());
                out.send(Evt::Converted { id, win, result });
            });
        }
        Cmd::ArchivedChannels { team, seq } => {
            bg(c, out, fail!(team; |e| Evt::Archived { team, seq, result: Err(e) }), move |c, out| {
                let result = c.archived_channels(&team).map_err(|e| e.to_string());
                out.send(Evt::Archived { team, seq, result });
            });
        }
        Cmd::Restore { team, id, win } => {
            bg(c, out, fail!(team, id; |e| Evt::Restored { team, id, win, result: Err(e) }), move |c, out| {
                let result = c.restore_channel(&id).map_err(|e| e.to_string());
                out.send(Evt::Restored { team, id, win, result });
            });
        }
        Cmd::AddMember { channel, win, user } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Add, error: Some(e) }), move |c, out| {
                let error = c.add_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Add, error });
            });
        }
        Cmd::RemoveMember { channel, win, user } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Remove, error: Some(e) }), move |c, out| {
                let error = c.remove_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Remove, error });
            });
        }
        Cmd::MemberRole { channel, win, user, admin } => {
            bg(c, out, fail!(channel, user; |e| Evt::MemberDone { channel, win, user, act: MemberAct::Admin(admin), error: Some(e) }), move |c, out| {
                let error = c.set_channel_admin(&channel, &user.id, admin).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, act: MemberAct::Admin(admin), error });
            });
        }
        Cmd::ConvertGroup { id, win, team, name, display } => {
            bg(c, out, fail!(id, team; |e| Evt::GroupConverted { id, win, team, result: Err(e) }), move |c, out| {
                let result = c.convert_group(&id, &team, &name, &display).map_err(|e| e.to_string());
                out.send(Evt::GroupConverted { id, win, team, result });
            });
        }
        Cmd::CommandList(team) => {
            // best effort, in the pool: without the list the built-in commands still work
            bg_rest(c, out, Fail::Silent, move |c, out| {
                if let Ok(v) = c.commands(&team) {
                    out.send(Evt::CommandList(team, commands::parse_list(&v)));
                }
            });
        }
        // user-triggered and as slow as the integration behind it: in the pool, and a refusal gives the text back like a failed send
        Cmd::Command { team, channel, root, command } => {
            bg(c, out, fail!(channel, root, command; |e| Evt::SendFailed { channel, root, msg: command, error: e, send_id: 0 }), move |c, out| match c.execute_command(&team, &channel, &root, &command) {
                Ok(v) => out.send(Evt::CommandDone(team, (channel, root), commands::trigger_of(&command).unwrap_or_default(), commands::outcome(&v))),
                Err(e) => out.send(Evt::SendFailed { channel, root, msg: command, error: e.to_string(), send_id: 0 }),
            });
        }
        // as slow as the integration behind them: in the pool
        Cmd::PostAction(click) => {
            bg(c, out, fail!(click; |e| Evt::ActionDone(click, Err(e))), move |c, out| {
                let result = c.post_action(&click).map_err(|e| e.to_string());
                out.send(Evt::ActionDone(click, result));
            });
        }
        Cmd::DialogSubmit { seq, body } => {
            bg(c, out, fail!(; |e| Evt::DialogAnswer(seq, Err(e))), move |c, out| out.send(Evt::DialogAnswer(seq, c.submit_dialog(body).map_err(|e| e.to_string()))));
        }
        Cmd::DialogLookup { seq, what } => {
            bg(c, out, fail!(; |e| Evt::DialogLookup(seq, Err(e))), move |c, out| out.send(Evt::DialogLookup(seq, c.dialog_lookup(what).map_err(|e| e.to_string()))));
        }
        Cmd::DialogExecute { seq, body } => {
            bg(c, out, fail!(; |e| Evt::DialogExecuted(seq, Err(e))), move |c, out| out.send(Evt::DialogExecuted(seq, c.execute_dialog(body).map_err(|e| e.to_string()))));
        }
        Cmd::Deleted { channel, since, drops } => out.send(Evt::Deleted(drops, c.deleted_since(&channel, since)?)),
        Cmd::Posts(ch) => out.send(Evt::Posts(ch.clone(), c.posts(&ch)?)),
        Cmd::Send { channel, root, msg, files, opts, pending_id, send_id } => match c.send_unless(ended, &channel, &root, &msg, &attach::ids(&files), &opts, &pending_id) {
            Ok(p) => out.send(Evt::Posted(priority::confirmed(p, |p| priority::unapplied(&opts, p).is_some(), |p| c.post_by_id(&p.id).ok()), send_id)),
            Err(e) => out.send(Evt::SendFailed { channel, root, msg, error: e.to_string(), send_id }),
        },
        // slow (a file can be 50 MB): its own thread, so the worker keeps serving everything else (and sign-out). The answer is always sent,
        // even when the thread panics.
        Cmd::Upload { uid, attempt, channel, path, name } => {
            let (c, out, stop) = (c.client.clone(), out.clone(), stop.clone());
            thread::spawn(move || {
                let _slot = attach::Slot; // the caller reserved it
                let work = || {
                    let (file, len) = attach::open_file(&path)?;
                    if stop.load(Ordering::Relaxed) {
                        return Err("signed out".to_string());
                    }
                    let o2 = out.clone();
                    attach::spawn_thumbnail(&name, &path, move |image| o2.send(Evt::Thumb { uid, image })); // does not hold the upload back
                    let before = attach::stamp(&file);
                    let id = c.upload(&channel, &name, &file, len).map_err(|e| e.to_string())?;
                    // it was read as it was sent: a change meanwhile means the server may have a cut or mixed file, which is not to be posted
                    if attach::stamp(&file) != before {
                        return Err("the file changed while it was uploading".into());
                    }
                    Ok(id)
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the upload stopped unexpectedly".into()));
                out.send(Evt::Uploaded { uid, attempt, result });
            });
        }
        // in the pool: the window takes only the answer it still waits for, so nothing depends on the order
        Cmd::Older { channel, before } => {
            bg(c, out, fail!(channel, before; |e| Evt::OlderFailed(channel, before, e)), move |c, out| match c.posts_before(&channel, &before) {
                Ok(p) => out.send(Evt::Older(channel, before, p)),
                Err(e) => out.send(Evt::OlderFailed(channel, before, e.to_string())),
            });
        }
        Cmd::Around { channel, post } => {
            bg(c, out, fail!(channel, post; |e| Evt::Around { channel, post, result: Err(e) }), move |c, out| {
                out.send(Evt::Around { result: c.posts_around(&channel, &post).map_err(|e| e.to_string()), channel, post });
            });
        }
        Cmd::Newer { channel, after } => {
            bg(c, out, fail!(channel, after; |e| Evt::Newer { channel, after, result: Err(e) }), move |c, out| {
                out.send(Evt::Newer { result: c.posts_after(&channel, &after).map_err(|e| e.to_string()), channel, after });
            });
        }
        Cmd::ThreadPage { root, from } => out.send(Evt::ThreadPage { result: c.thread_page(&root, from.as_ref().map(|(id, at)| (id.as_str(), *at))).map_err(|e| e.to_string()), root, from }),
        Cmd::Thread(root, cap) => match c.thread(&root, cap) {
            Ok(f) => out.send(Evt::ThreadPosts(root, cap, f)),
            Err(e) => out.send(Evt::ThreadFailed(root, e.to_string())),
        },
        Cmd::Users(ids) => {
            // one request for many ids; ids the server does not return (deleted users) become "(unknown)" so they are not asked again
            bg_rest(c, out, fail!(ids; |_e| Evt::NamesFailed(ids)), move |c, out| match c.users_by_ids(&ids) {
                Ok(found) => {
                    let names = ids.into_iter().map(|id| {
                        let n = found.iter().find(|u| u.id == id).map_or_else(|| "(unknown)".to_string(), |u| u.username.clone());
                        (id, n)
                    });
                    out.send(Evt::Names(names.collect()));
                    out.send(Evt::Deactivated(found.iter().filter(|u| u.delete_at > 0).map(|u| u.id.clone()).collect()));
                    // read with the name; live `user_updated` events keep it right, and a reconnect asks again (`Cmd::CustomStatuses`)
                    out.send(Evt::CustomStatuses(found.into_iter().filter(|u| u.custom_status.is_some()).map(|u| (u.id, u.custom_status)).collect()));
                }
                // A 4xx (e.g. one malformed id) fails the same way forever: give up on these ids. Anything else may be a blip: retry later.
                Err(e) if is_client_error(e.as_ref()) => out.send(Evt::Names(ids.into_iter().map(|id| (id, "(unknown)".to_string())).collect())),
                Err(_) => out.send(Evt::NamesFailed(ids)),
            });
        }
        Cmd::Login { .. } | Cmd::LoginToken { .. } | Cmd::SsoOptions { .. } | Cmd::LoginSso { .. } | Cmd::Resume { .. } | Cmd::Logout | Cmd::Abandon => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::{reply, scripted};
    use crate::servers_live::tests::fake;
    use std::sync::mpsc::channel;

    const OVER: &str = "HTTP/1.1 401 Unauthorized\r\nX-Version-Id: 12.2.1\r\nContent-Length: 46\r\nConnection: close\r\n\r\n{\"id\":\"api.context.session_expired.app_error\"}";
    const GATEWAY: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno";
    const MFA: &str = "HTTP/1.1 401 Unauthorized\r\nX-Version-Id: 12.2.1\r\nContent-Length: 43\r\nConnection: close\r\n\r\n{\"id\":\"api.context.mfa_required.app_error\"}";

    fn task(f: impl FnOnce() + Send + 'static) -> Task {
        Box::new(f)
    }

    /// A sign-in attempt that the other tests, which start their own, never make stale.
    const ATTEMPT: u64 = u64::MAX;

    /// What a Mattermost with nothing in it answers.
    fn account(what: &str) -> Option<String> {
        let body = match what.trim_start_matches("GET /api/v4") {
            "POST /api/v4/users/login" => return Some(reply("200 OK", 0, "{}").replacen("\r\n", "\r\nToken: sess\r\n", 1)),
            "/users/me" => r#"{"id":"me","username":"ann"}"#,
            "/users/me/teams" => "[]",
            _ => "{}",
        };
        Some(reply("200 OK", 0, body))
    }

    #[test]
    fn a_sign_in_without_the_multi_factor_a_server_requires_says_so() {
        for (status, id, said, times) in [("403 Forbidden", "api.context.mfa_required.app_error", true, 2), ("403 Forbidden", "api.context.permissions.app_error", false, 2), ("500 Internal Server Error", "x", false, 1)] {
            let (tx, asked) = channel();
            let base = scripted(move |what, _| {
                let _ = tx.send(what.to_string());
                if what == "GET /api/v4/users/me/teams" { Some(reply(status, 0, &format!(r#"{{"id":"{id}"}}"#))) } else { account(what) }
            });
            let Err(e) = sign_in(login(&base, ATTEMPT)) else { panic!("signed in") };
            assert!(matches!(*e, Evt::Err(e) if (e == NEEDS_MFA) == said), "{id}");
            let asked: Vec<_> = asked.try_iter().collect();
            assert!(asked.iter().any(|a| a == LOGOUT), "no session is left behind");
            assert_eq!(asked.iter().filter(|a| *a == "GET /api/v4/users/me/teams").count(), times, "{status}");
        }
    }

    /// A server that answers like `account`, `/users/me` only once the sender is used or gone, and tells of every request.
    fn slow() -> (String, Sender<()>, Receiver<String>) {
        let ((go, wait), (tx, asked)) = (channel::<()>(), channel());
        let wait = Mutex::new(wait);
        let base = scripted(move |what, _| {
            let _ = tx.send(what.to_string());
            if what == "GET /api/v4/users/me" {
                let _ = wait.lock().unwrap().recv();
            }
            account(what)
        });
        (base, go, asked)
    }

    fn start() -> (Sender<Cmd>, Receiver<Evt>) {
        let ((tx, cmds), (evts, rx)) = (channel(), sync_channel(EVT_QUEUE));
        thread::spawn(move || worker(cmds, Out(evts, egui::Context::default(), None)));
        (tx, rx)
    }

    fn login(url: &str, attempt: u64) -> Cmd {
        Cmd::Login { url: url.into(), user: "ann".into(), pass: "x".into(), mfa: String::new(), attempt }
    }

    fn until<T>(rx: &Receiver<T>, what: &str, mut is: impl FnMut(&T) -> bool) -> Vec<T> {
        let mut got = Vec::new();
        while !got.last().is_some_and(&mut is) {
            got.push(rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no {what}")));
        }
        got
    }

    const LOGOUT: &str = "POST /api/v4/users/logout";

    #[test]
    fn a_hung_sign_in_holds_up_neither_the_next_one_nor_its_events() {
        let (hung, go, asked) = slow();
        let (cmds, rx) = start();
        cmds.send(login(&hung, ATTEMPT - 1)).unwrap();
        until(&asked, "first sign-in", |a| a.ends_with("/users/me"));
        cmds.send(login(&scripted(|what, _| account(what)), ATTEMPT)).unwrap();
        let got = until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
        let shown: Vec<_> = got.iter().filter(|e| matches!(e, Evt::Attempt(_) | Evt::Me(_) | Evt::Teams(_) | Evt::Err(_))).collect();
        assert!(matches!(shown[..], [Evt::Attempt(a), Evt::Attempt(ATTEMPT), Evt::Me(_), Evt::Teams(_)] if *a == ATTEMPT - 1));
        // the first one goes on: its session, which nobody will use, is ended, and the window hears nothing of it
        drop(go);
        until(&asked, "sign-out of the unused session", |a| a == LOGOUT);
        assert!(!rx.try_iter().any(|e| matches!(e, Evt::Attempt(_) | Evt::Me(_) | Evt::Teams(_) | Evt::Err(_))));
    }

    #[test]
    fn a_sign_in_that_is_given_up_or_signed_out_of_leaves_no_session() {
        for (end, resumed) in [(Cmd::Abandon, false), (Cmd::Logout, false), (Cmd::Abandon, true), (Cmd::Logout, true)] {
            let revoked = !resumed || matches!(end, Cmd::Logout); // (a resumed session stays valid for the next start)
            let (base, go, asked) = slow();
            let (cmds, rx) = start();
            cmds.send(if resumed { Cmd::Resume { url: base, token: "t".into(), pat: false, attempt: ATTEMPT } } else { login(&base, ATTEMPT) }).unwrap();
            until(&asked, "sign-in", |a| a.ends_with("/users/me"));
            cmds.send(end).unwrap();
            cmds.send(Cmd::Favs).unwrap(); // needs a session
            drop(go);
            until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
            let mut seen = Vec::new();
            while let Ok(a) = asked.recv_timeout(Duration::from_millis(500)) {
                seen.push(a);
            }
            assert_eq!(seen.iter().filter(|a| *a == LOGOUT).count(), usize::from(revoked), "resumed: {resumed}, {seen:?}");
        }
    }

    /// A worker signed in to `base`.
    fn on(base: &str) -> (Sender<Cmd>, Receiver<Evt>) {
        let (cmds, rx) = start();
        cmds.send(Cmd::Resume { url: base.into(), token: "t".into(), pat: false, attempt: ATTEMPT }).unwrap();
        until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
        (cmds, rx)
    }

    fn say(n: u64) -> Cmd {
        let pending_id = format!("me:{}:{n}", jiff::Timestamp::now().as_millisecond());
        Cmd::Send { channel: "c1".into(), root: String::new(), msg: n.to_string(), files: vec![], opts: Default::default(), pending_id, send_id: n }
    }

    /// `account`, and posts come back as they were sent.
    fn echo(what: &str, body: &str) -> Option<String> {
        if what != "POST /api/v4/posts" {
            return account(what);
        }
        let mut post: serde_json::Value = serde_json::from_str(body).unwrap();
        (post["id"], post["user_id"]) = (post["message"].clone(), "me".into());
        Some(reply("201 Created", 0, &post.to_string()))
    }

    #[test]
    fn nothing_is_sent_once_the_user_signed_out() {
        for end in [Cmd::Logout, Cmd::Abandon] {
            let (tx, asked) = channel();
            let base = scripted(move |what, _| {
                let _ = tx.send(what.to_string());
                if what == "POST /api/v4/posts" { None } else { account(what) } // the answer to a message is lost
            });
            let (cmds, rx) = on(&base);
            cmds.send(say(1)).unwrap();
            until(&asked, "first try", |a| a == "POST /api/v4/posts");
            cmds.send(say(2)).unwrap();
            cmds.send(end).unwrap();
            cmds.send(Cmd::Favs).unwrap(); // (what was read ahead is still done, in order)
            let got = until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
            let failed: Vec<u64> = got.iter().filter_map(|e| if let Evt::SendFailed { send_id, .. } = e { Some(*send_id) } else { None }).collect();
            assert_eq!(failed, [1, 2]);
            assert!(!asked.try_iter().any(|a| a == "POST /api/v4/posts"));
        }
    }

    #[test]
    fn signing_out_during_a_sign_in_that_was_already_given_up_ends_its_session_once() {
        let (base, go, asked) = slow();
        let (cmds, rx) = start();
        cmds.send(login(&base, 0)).unwrap();
        until(&asked, "sign-in", |a| a.ends_with("/users/me"));
        set_gen(1); // (the other tests' attempts are never stale)
        cmds.send(Cmd::Logout).unwrap();
        cmds.send(Cmd::Favs).unwrap();
        drop(go);
        until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
        let mut seen = Vec::new();
        while let Ok(a) = asked.recv_timeout(Duration::from_millis(500)) {
            seen.push(a);
        }
        assert_eq!(seen, [LOGOUT], "and it asks for nothing more");
    }

    #[test]
    fn the_threads_of_a_session_end_with_it() {
        let ((out, _rx), mut sess) = (out(), None);
        let client = Client::from_token(&scripted(|what, _| account(what)), "t").unwrap();
        let me = client.me().unwrap();
        install(SignedIn { client, pat: false, fresh: false, me, teams: vec![], order: None, caps: Default::default() }, &mut sess, &out);
        let pool = Arc::downgrade(&sess.as_ref().unwrap().pool.shared); // (each thread holds one)
        assert!(pool.strong_count() > POOL_THREADS);
        stop_session(&mut sess, false);
        let started = Instant::now();
        while pool.strong_count() > 0 {
            assert!(started.elapsed() < Duration::from_secs(10), "{} threads are left", pool.strong_count());
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_hung_page_of_messages_names_or_scheduled_list_holds_up_no_message() {
        let ((go, wait), (tx, asked)) = (channel::<()>(), channel());
        let wait = Mutex::new(wait);
        let base = scripted(move |what, body| {
            if what.contains("before=") || what.contains("after=") || what.ends_with("/users/ids") || what.contains("/posts/scheduled") {
                tx.send(()).unwrap();
                let _ = wait.lock().unwrap().recv();
            }
            echo(what, body)
        });
        let (cmds, rx) = on(&base);
        let hung = |n| (0..n).for_each(|_| asked.recv_timeout(Duration::from_secs(10)).expect("a request"));
        // first, and alone: names take only a shared thread, and the four others may hold all of those (until they give up, after `SILENCE`)
        cmds.send(Cmd::Users(vec!["u1".into()])).unwrap();
        hung(1);
        cmds.send(Cmd::Older { channel: "c1".into(), before: "p1".into() }).unwrap();
        cmds.send(Cmd::Around { channel: "c1".into(), post: "p1".into() }).unwrap();
        cmds.send(Cmd::Newer { channel: "c1".into(), after: "p1".into() }).unwrap();
        cmds.send(Cmd::Sched(Op::List { team: "t1".into() })).unwrap();
        hung(4);
        (1..=3).for_each(|n| cmds.send(say(n)).unwrap());
        let answer = |e: &Evt| matches!(e, Evt::Sched(_) | Evt::Older(..) | Evt::OlderFailed(..) | Evt::Around { .. } | Evt::Newer { .. } | Evt::Names(_) | Evt::NamesFailed(_));
        let got = until(&rx, "messages", |e| matches!(e, Evt::Posted(_, 3)));
        assert!(!got.iter().any(answer), "a message waited until a hung request gave up");
        let sent: Vec<u64> = got.iter().filter_map(|e| if let Evt::Posted(_, n) = e { Some(*n) } else { None }).collect();
        assert_eq!(sent, [1, 2, 3], "and they stay in order");
        drop(go);
        let mut left = 5;
        until(&rx, "pages, names and list", |e| { left -= usize::from(answer(e)); left == 0 });
    }

    #[test]
    fn a_hung_server_delays_nothing_of_the_next_one() {
        let calls = || {
            let two = vec!["u1".into(), "u2".into()];
            let complete = |seq| Cmd::Complete { seq, kind: complete::Kind::Mention, team: "t1".into(), channel: "c1".into(), prefix: "a".into() };
            [Cmd::Typing("c1".into(), String::new()), Cmd::Statuses(two), Cmd::SaveRecent("me".into(), "[]".into()), complete(1), complete(2), Cmd::Favs, Cmd::Flags]
        };
        // a server that tells of each such request; `wait`: and never answers it
        let server = |wait: Option<Receiver<()>>| {
            let (tx, asked) = channel();
            let wait = wait.map(Mutex::new);
            let base = scripted(move |what, body| {
                if ["typing", "status/ids", "autocomplete", "preferences"].iter().any(|w| what.contains(w)) && !what.contains("teams_order") {
                    let _ = tx.send(what.to_string());
                    let _ = wait.as_ref().map(|w| w.lock().unwrap().recv());
                }
                echo(what, body)
            });
            (base, asked)
        };
        let (_go, wait) = channel();
        let ((hung, stuck), (fine, asked)) = (server(Some(wait)), server(None));
        let (cmds, rx) = on(&hung);
        calls().into_iter().for_each(|c| cmds.send(c).unwrap());
        (POOL_KEPT..POOL_THREADS).for_each(|_| drop(stuck.recv_timeout(Duration::from_secs(10)).expect("a request on every shared thread"))); // (the kept ones may be free)
        cmds.send(Cmd::Abandon).unwrap();
        cmds.send(Cmd::Resume { url: fine, token: "t".into(), pat: false, attempt: ATTEMPT }).unwrap();
        until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
        calls().into_iter().for_each(|c| cmds.send(c).unwrap());
        let got: Vec<String> = calls().iter().map(|_| asked.recv_timeout(Duration::from_secs(5)).expect("a request that waited for the old server")).collect();
        assert_eq!(got.iter().filter(|w| w.contains("autocomplete")).count(), 2, "{got:?}");
    }

    /// Burn-on-read switched on while signed in: known before the list whose gaps it explains.
    #[test]
    fn a_draft_list_comes_after_the_burn_on_read_setting() {
        let base = scripted(|what, body| if what.contains("/config/client") { Some(reply("200 OK", 0, r#"{"EnableBurnOnRead":"true","FeatureFlagBurnOnRead":"true","BurnOnReadDurationSeconds":"600"}"#)) } else { echo(what, body) });
        let (cmds, rx) = on(&base);
        cmds.send(Cmd::DraftsFetch("t1".into())).unwrap();
        let got = until(&rx, "drafts", |e| matches!(e, Evt::DraftsFetched { .. }));
        // somewhere before the list: an event of another request may come between them
        assert!(got.iter().any(|e| matches!(e, Evt::BurnOffered(true, 600))));
        // a setting that cannot be read gives no list
        let base = scripted(|what, body| if what.contains("/config/client") { Some(reply("500 Internal Server Error", 0, "{}")) } else { echo(what, body) });
        let (cmds, rx) = on(&base);
        cmds.send(Cmd::DraftsFetch("t1".into())).unwrap();
        let got = until(&rx, "drafts", |e| matches!(e, Evt::DraftsFetched { .. }));
        assert!(got.iter().any(|e| matches!(e, Evt::DraftsFetched { result: Err(_), .. })));
    }

    #[test]
    fn only_a_session_mattermost_calls_over_is_forgotten() {
        for (answer, over) in [(OVER, true), (MFA, false), (GATEWAY, false)] {
            for pat in [false, true] {
                let (base, _conns) = fake(channel().0, move |p| p.starts_with("/users/me").then_some(answer));
                let ((tx, cmds), (evts, rx)) = (channel(), sync_channel(64));
                tx.send(Cmd::Resume { url: base, token: "t".into(), pat, attempt: 0 }).unwrap();
                drop(tx);
                worker(cmds, Out(evts, egui::Context::default(), None));
                let failed = rx.try_iter().find_map(|e| if let Evt::ResumeFailed { expired, error, .. } = e { Some((expired, error)) } else { None });
                let (expired, error) = failed.expect("an answer");
                assert_eq!((expired, error.contains("without saying")), (over, !over), "{answer} {pat}");
            }
        }
    }

    #[test]
    fn a_refused_background_job_is_a_hint_for_the_one_session_check() {
        for (answer, hint) in [(OVER, true), (GATEWAY, false)] {
            let (base, _conns) = fake(channel().0, move |p| p.contains("/preferences/").then_some(answer));
            let ((out, _rx), mut sess, client) = (out(), None, Client::from_token(&base, "t").unwrap());
            let me = client.me().unwrap();
            install(SignedIn { client, pat: false, fresh: false, me, teams: vec![], order: None, caps: Default::default() }, &mut sess, &out);
            let s = sess.as_ref().unwrap();
            for run in [bg, bg_rest] {
                s.refused.store(false, Ordering::Relaxed);
                let (tx, rx) = channel();
                run(s, &out, Fail::Silent, Box::new(move |c: &Client, _: &Out| tx.send(c.favorite_ids().is_err()).unwrap()));
                assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap());
                assert_eq!(s.refused.load(Ordering::Relaxed), hint);
            }
            s.stop.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn a_session_ends_only_when_mattermost_says_so_twice() {
        assert!(SESSION_CHECK[2] >= Duration::from_secs(30), "Mattermost says so too while its database fails");
        let [now, soon, gap, never] = [Duration::ZERO, Duration::from_millis(50), Duration::from_secs(1), Duration::from_secs(1000)];
        type Answers = [Option<&'static str>; 3]; // to the live connection, then the first question and the later ones (None: as usual)
        // `ask`: some request of the app is refused
        thread::scope(|all| for (name, [socket, first, later], ask, times, over) in [
            ("a request was refused", [None, Some(OVER), Some(OVER)], true, [now, never, gap], true),
            ("nobody does anything", [None, Some(OVER), Some(OVER)], false, [never, soon, gap], true),
            ("the connection is refused too", [Some(OVER), Some(OVER), Some(OVER)], false, [now, never, gap], true),
            ("said once", [None, Some(OVER), None], true, [now, never, gap], false),
            ("refused for another reason", [None, Some(MFA), Some(MFA)], true, [now, never, gap], false),
            ("a gateway refuses everything", [Some(GATEWAY); 3], true, [now, soon, gap], false),
            ("a gateway refuses the connection", [Some(GATEWAY), None, None], false, [now, soon, gap], false),
        ] as [(&'static str, Answers, bool, [Duration; 3], bool); 7] {
            all.spawn(move || {
                let asked = Arc::new(Mutex::new(Vec::new()));
                let seen = asked.clone();
                let (base, _conns) = fake(channel().0, move |p| match p {
                    "/websocket" => socket,
                    "/users/me/status" => {
                        let mut seen = seen.lock().unwrap();
                        seen.push(Instant::now());
                        if seen.len() == 1 { first } else { later }
                    }
                    "/users/status/ids" => Some(first.unwrap_or(OVER)),
                    _ => None,
                });
                let (tx, rx) = sync_channel(4096);
                let (c, stop) = (Client::from_token(&base, "t").unwrap(), Arc::new(AtomicBool::new(false)));
                let live = thread::spawn({ let (c, stop) = (c.clone(), stop.clone()); move || live_events(c, &Out(tx, egui::Context::default(), None), stop, times) });
                // connected, or refused
                assert!(matches!(rx.recv_timeout(Duration::from_secs(20)), Ok(Evt::Retry(n)) if n == u32::from(socket.is_some())), "{name}");
                if ask {
                    assert!(c.statuses(&["me".into()]).is_empty());
                }
                // (looked at every 2 s; refused, it tries again after 3 to 4.5 s)
                let mut ended = false;
                while !ended && let Ok(e) = rx.recv_timeout(Duration::from_secs(if over { 20 } else { 6 })) {
                    ended = matches!(e, Evt::SessionEnded);
                }
                assert_eq!(ended, over, "{name}");
                let asked = asked.lock().unwrap().clone();
                if over {
                    assert!(asked.len() == 2 && asked[0].elapsed() >= gap, "{name}: not twice, or too soon");
                } else {
                    // its own answer is no reason to ask again
                    assert!(times[1] != never || asked.len() == if later.is_some() { 1 } else { 2 }, "{name}: asked {} times", asked.len());
                    assert!(!live.is_finished(), "{name}: it goes on");
                    stop.store(true, Ordering::Relaxed);
                }
                live.join().unwrap();
            });
        });
    }

    #[test]
    fn one_thread_runs_jobs_in_order() {
        let pool = Pool::new(1, 0, 16);
        let (tx, rx) = channel();
        for n in 0..10 {
            let tx = tx.clone();
            assert!(pool.submit(Lane::Asked, task(move || tx.send(n).unwrap()), task(|| {})));
        }
        let got: Vec<i32> = (0..10).map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
        assert_eq!(got, (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn what_someone_waits_for_goes_first_and_never_finds_every_thread_taken() {
        let ((go, hold), (tx, rx)) = (channel::<()>(), channel());
        let hold = Arc::new(Mutex::new(hold));
        let pool = Pool::new(3, 1, 8);
        let hung = |lane| {
            let (tx, hold) = (tx.clone(), hold.clone());
            assert!(pool.submit(lane, task(move || { tx.send(0).unwrap(); let _ = lock(&hold).recv(); }), task(|| {})));
        };
        let say = |lane, n| { let tx = tx.clone(); assert!(pool.submit(lane, task(move || tx.send(n).unwrap()), task(|| {}))); };
        let next = || rx.recv_timeout(Duration::from_secs(5)).expect("a free thread");
        (0..4).for_each(|_| hung(Lane::Rest)); // two run, two wait
        assert_eq!([next(), next()], [0, 0]);
        say(Lane::Asked, 1);
        assert_eq!(next(), 1, "one thread is kept");
        hung(Lane::Asked);
        assert_eq!(next(), 0);
        say(Lane::Rest, 3);
        say(Lane::Asked, 2);
        go.send(()).unwrap(); // whichever thread is free first
        assert_eq!(next(), 2, "before what waited longer");
    }

    /// Run by hand (bead mtl-kom4): how long a click waits behind 250 look-ups of 50 ms, in one queue as before and in its own lane.
    #[test]
    #[ignore = "a measurement"]
    fn perf_pool_wait() {
        for (name, kept, lane) in [("one queue", 0, Lane::Rest), ("own lane", POOL_KEPT, Lane::Asked)] {
            let mut waits: Vec<Duration> = (0..5).map(|_| {
                let pool = Pool::new(POOL_THREADS, kept, POOL_QUEUE);
                (0..250).for_each(|_| assert!(pool.submit(Lane::Rest, task(|| thread::sleep(Duration::from_millis(50))), task(|| {}))));
                let ((tx, rx), asked) = (channel(), Instant::now());
                assert!(pool.submit(lane, task(move || tx.send(asked.elapsed()).unwrap()), task(|| {})));
                rx.recv().unwrap()
            }).collect();
            waits.sort();
            eprintln!("{name}: median {:?}, worst {:?}", waits[2], waits[4]);
        }
    }

    #[test]
    fn never_more_jobs_at_once_than_threads() {
        let pool = Pool::new(3, 0, 64);
        let (now, peak, done) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        for _ in 0..20 {
            let (now, peak, done) = (now.clone(), peak.clone(), done.clone());
            assert!(pool.submit(
                Lane::Asked,
                task(move || {
                    peak.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(5));
                    now.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::SeqCst);
                }),
                task(|| {}),
            ));
        }
        while done.load(Ordering::SeqCst) < 20 {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(peak.load(Ordering::SeqCst) <= 3);
    }

    #[test]
    fn a_panic_is_reported_and_the_pool_lives_on() {
        let pool = Pool::new(1, 0, 4);
        let (tx, rx) = channel();
        let t2 = tx.clone();
        assert!(pool.submit(Lane::Asked, task(|| panic!("boom")), task(move || t2.send("panicked").unwrap())));
        assert!(pool.submit(Lane::Asked, task(move || tx.send("next job ran").unwrap()), task(|| {})));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "panicked");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "next job ran");
    }

    fn out() -> (Out, Receiver<Evt>) {
        let (tx, rx) = sync_channel(EVT_QUEUE);
        (Out(tx, egui::Context::default(), None), rx)
    }

    /// A panic in a decoder or a job is caught (`catch_unwind`): with `panic = "abort"` it would end the app instead.
    #[test]
    fn the_release_profile_keeps_unwinding() {
        let release = include_str!("../Cargo.toml").split("[profile.release]").nth(1).unwrap();
        assert!(release.split("\n[").next().unwrap().lines().any(|l| l.starts_with("panic = \"unwind\"")));
    }

    #[test]
    fn an_update_check_while_one_runs_is_answered() {
        let (o, rx) = out();
        UPDATE_CHECK.store(true, Ordering::SeqCst); // one started before a server switch
        check_for_updates(&o, true, String::new());
        UPDATE_CHECK.store(false, Ordering::SeqCst);
        assert!(matches!(rx.try_recv(), Ok(Evt::Update { manual: true, result: Err(_) })));
    }

    #[test]
    fn a_full_event_queue_drops_typing_but_never_blocks_on_it() {
        let (tx, rx) = sync_channel(1);
        let o = Out(tx, egui::Context::default(), None);
        o.send(Evt::Err("real".into()));
        o.send(Evt::Typing("c".into(), "u".into(), std::time::Instant::now())); // would block forever if it waited
        o.send(Evt::Statuses(vec![("u".into(), "away".into(), None)]));
        assert!(matches!(rx.try_recv(), Ok(Evt::Err(_))));
        assert!(rx.try_recv().is_err(), "the low-value events were dropped");
        assert!(low_value(&Evt::Typing(String::new(), String::new(), std::time::Instant::now())));
        assert!(!low_value(&Evt::Statuses(vec![])) && !low_value(&Evt::Err(String::new())));
    }

    #[test]
    fn a_full_event_queue_holds_an_answer_back_until_there_is_room_or_the_session_ends() {
        let (tx, rx) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let o = Out(tx, egui::Context::default(), None).gated(&stop);
        let send = |text: &'static str| { let o = o.clone(); thread::spawn(move || o.send(Evt::Err(text.into()))) };
        send("one").join().unwrap();
        let two = send("two");
        thread::sleep(FULL_LOOK * 3);
        assert!(!two.is_finished(), "nothing is lost");
        assert!(matches!(rx.recv(), Ok(Evt::Err(e)) if e == "one"));
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Evt::Err(e)) if e == "two"));
        two.join().unwrap();
        send("three").join().unwrap();
        let four = send("four");
        stop.store(true, Ordering::Relaxed);
        let started = Instant::now();
        while !four.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(5), "it waits for ever");
            thread::sleep(FULL_LOOK);
        }
    }

    #[test]
    fn a_window_that_does_not_listen_loses_live_events_and_is_told_to_read_everything_again() {
        let (base, conns) = fake(channel().0, |_| None);
        let (tx, rx) = sync_channel(3);
        let (c, stop) = (Client::from_token(&base, "t").unwrap(), Arc::new(AtomicBool::new(false)));
        let live = thread::spawn({ let stop = stop.clone(); move || live_events(c, &Out(tx, egui::Context::default(), None), stop, SESSION_CHECK) });
        let mut ws = conns.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut deleted = |n: usize| {
            let post = serde_json::json!({"id": format!("p{n}"), "user_id": "u", "channel_id": "c", "message": ""}).to_string();
            ws.send(tungstenite::Message::text(serde_json::json!({"event": "post_deleted", "data": {"post": post}}).to_string())).unwrap();
        };
        (0..20).for_each(&mut deleted);
        thread::sleep(LIVE_WAIT + Duration::from_secs(1)); // (it waits once, not for each)
        let before = until(&rx, "end of the gap", |e| matches!(e, Evt::Resync));
        assert!(matches!(&before[..4], [Evt::Retry(0), Evt::PostDeleted(a, _), Evt::PostDeleted(b, _), Evt::Retry(1)] if a == "p0" && b == "p1"));
        // the gap is told before anything newer; it counts as a drop, so that the deleted posts are asked for until they are known
        assert!(!before[4..].iter().any(|e| matches!(e, Evt::PostDeleted(..))));
        deleted(20);
        let after = until(&rx, "newer event", |e| matches!(e, Evt::PostDeleted(..)));
        assert!(matches!(after.last(), Some(Evt::PostDeleted(p, _)) if p == "p20"));
        assert!(matches!(after[after.len() - 2], Evt::Retry(0)), "the banner goes");
        stop.store(true, Ordering::Relaxed);
        live.join().unwrap();
    }

    #[test]
    fn a_send_without_a_session_is_answered_and_gives_its_text_back() {
        let (o, rx) = out();
        let (tx, crx) = std::sync::mpsc::channel();
        tx.send(Cmd::Send { channel: "c".into(), root: String::new(), msg: "text".into(), files: vec![], opts: Default::default(), pending_id: String::new(), send_id: 7 }).unwrap();
        drop(tx);
        worker(crx, o);
        assert!(matches!(rx.try_recv(), Ok(Evt::SendFailed { send_id: 7, msg, .. }) if msg == "text"));
    }

    fn pin_fail(id: &str) -> Fail {
        let id = id.to_string();
        fail!(id; |e| Evt::PinResult { id, pin: true, error: Some(e) })
    }

    #[test]
    fn a_panicking_job_gives_its_failure_event_and_a_silent_one_nothing() {
        let pool = Pool::new(1, 0, 4);
        let (out, rx) = out();
        submit(&pool, Lane::Asked, &out, pin_fail("p1"), Box::new(|| panic!("boom")));
        submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| panic!("boom")));
        let (done_tx, done_rx) = channel();
        assert!(pool.submit(Lane::Asked, Box::new(move || done_tx.send(()).unwrap()), task(|| {}))); // runs after both
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Evt::PinResult { id, error: Some(e), .. }) if id == "p1" && e == PANICKED));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_full_queue_gives_the_same_failure_event() {
        let pool = Pool::new(1, 0, 1);
        let (out, rx) = out();
        let (hold_tx, hold_rx) = channel::<()>();
        let (started_tx, started_rx) = channel();
        submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(move || { started_tx.send(()).unwrap(); let _ = hold_rx.recv(); }));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| {})); // takes the one place in the queue
        submit(&pool, Lane::Asked, &out, pin_fail("p2"), Box::new(|| {}));
        submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| {})); // refused, but silent
        assert!(matches!(rx.try_recv(), Ok(Evt::PinResult { id, error: Some(e), .. }) if id == "p2" && e == QUEUE_FULL));
        assert!(rx.try_recv().is_err());
        drop(hold_tx);
    }

    #[test]
    fn a_kind_is_free_again_after_a_panic_a_refusal_and_a_normal_end() {
        static K: AtomicBool = AtomicBool::new(false);
        let pool = Pool::new(1, 0, 2);
        let (out, _rx) = out();
        let (go_tx, go_rx) = channel::<()>();
        let (done_tx, done_rx) = channel();
        let t = once(&K, task(|| panic!("boom"))).unwrap();
        assert!(once(&K, task(|| {})).is_none()); // one is waiting: the second is dropped
        submit(&pool, Lane::Asked, &out, Fail::Silent, t);
        assert!(pool.submit(Lane::Asked, task(move || done_tx.send(()).unwrap()), task(|| {})));
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!K.load(Ordering::SeqCst)); // freed by the panic
        // refused: the one thread is held, the queue (2) is full
        let (started_tx, started_rx) = channel();
        submit(&pool, Lane::Asked, &out, Fail::Silent, task(move || { started_tx.send(()).unwrap(); let _ = go_rx.recv(); }));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        submit(&pool, Lane::Asked, &out, Fail::Silent, task(|| {}));
        submit(&pool, Lane::Asked, &out, Fail::Silent, task(|| {}));
        submit(&pool, Lane::Asked, &out, Fail::Silent, once(&K, task(|| {})).unwrap());
        assert!(!K.load(Ordering::SeqCst)); // freed by the refusal
        drop(go_tx);
    }

    #[test]
    fn a_full_queue_refuses_instead_of_growing() {
        let pool = Pool::new(1, 0, 2);
        let (hold_tx, hold_rx) = channel::<()>();
        let (started_tx, started_rx) = channel();
        assert!(pool.submit(Lane::Asked, task(move || { started_tx.send(()).unwrap(); let _ = hold_rx.recv(); }), task(|| {})));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // the one thread is busy; nothing leaves the queue now
        assert!(pool.submit(Lane::Asked, task(|| {}), task(|| {})));
        assert!(pool.submit(Lane::Asked, task(|| {}), task(|| {})));
        assert!(!pool.submit(Lane::Asked, task(|| {}), task(|| {})));
        drop(hold_tx);
    }
}
