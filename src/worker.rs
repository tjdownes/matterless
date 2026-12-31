// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The worker side: the thread that does the REST calls, the signed-in `Session`, the media threads and `handle`, the one place a `Cmd` becomes work (`run`).

use crate::sync::lock;
use crate::api::*;
use crate::mediathreads::*;
use crate::proto::{Cmd, Evt, Key};
use crate::{attach, priority, teams};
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

mod run; // (below `fail!`, which it uses)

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
        if result.as_ref().is_ok_and(|a| a.offer.is_some()) {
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
    /// The viewer's sharp picture: a big download that must hold up nothing else.
    sharp: Sender<crate::mediathreads::Sharp>,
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
    /// Why it is not known: the server could not be reached, and there is a saved copy to read meanwhile.
    account: Result<Account, String>,
}

struct Account {
    me: Me,
    teams: Vec<Team>,
    order: Option<String>,
    caps: priority::Caps,
}

impl Account {
    fn show(self, out: &Out) {
        out.send(Evt::Me(self.me));
        out.send(Evt::Teams(teams::order(self.teams, self.order.as_deref().unwrap_or_default())));
        out.send(Evt::TeamsOrderRead(self.order));
        out.send(Evt::Caps(self.caps));
    }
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
        Cmd::Resume { url, token, pat, attempt, offline } => {
            let c = Client::from_token(&url, &token);
            c.as_ref().map_err(|e| e.to_string().into()).and_then(|c| load(c.clone(), false, pat, attempt)).or_else(|e| {
                if let Ok(c) = &c && offline && is_unreachable(e.as_ref()) {
                    return Ok(SignedIn { client: c.clone(), pat, fresh: false, account: Err(e.to_string()) });
                }
                let refused = is_unauthorized(e.as_ref()) || (pat && e.to_string().starts_with(TOKEN_REJECTED));
                // a gateway's 401 is no reason to forget the saved sign-in
                let expired = refused && c.is_ok_and(|c| c.session_refused() == Some(true));
                let error = if refused && !expired { "it, or a gateway in front of it, answered 401 without saying that your session is over".into() } else { e.to_string() };
                Err(Box::new(Evt::ResumeFailed { url, pat, expired, unreachable: is_unreachable(e.as_ref()), error }))
            })
        }
        Cmd::SsoOptions { url, .. } => Err(Box::new(Evt::SsoOptions(Client::public_config(&url).map(|(base, v)| (base, crate::sso::providers(&v))).map_err(|e| e.to_string())))),
        _ => unreachable!("not a sign-in"),
    }
}

/// Load the account. Fails on an expired token before anything is shown.
fn load(c: Client, fresh: bool, pat: bool, attempt: u64) -> Result<SignedIn, Box<dyn Error>> {
    let r = load_inner(&c, pat, attempt);
    // For a fresh login, don't leave a live token on the server when we could not finish signing in.
    // Never for a resumed token: a network blip must not destroy a session that is still valid.
    if r.is_err() && fresh {
        let _ = c.logout();
    }
    Ok(SignedIn { client: c, pat, fresh, account: Ok(r?) })
}

const NEEDS_MFA: &str = "This server requires multi-factor authentication and your account has none yet. Sign in to the server in your browser once to set it up, then sign in here with a code.";

fn load_inner(c: &Client, pat: bool, attempt: u64) -> Result<Account, Box<dyn Error>> {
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
    Ok(Account { me, teams, order, caps })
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
fn install(SignedIn { client: c, pat, account, .. }: SignedIn, sess: &mut Option<Session>, out: &Out) {
    let known = account.is_ok();
    match account {
        Ok(a) => a.show(out),
        Err(error) => out.send(Evt::Offline { url: c.base().to_string(), error }),
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (c2, o2, s2) = (c.clone(), out.clone(), stop.clone());
    thread::spawn(move || live_events(c2, &o2, s2, SESSION_CHECK));
    if known {
        out.send(Evt::Session { server: c.base().to_string(), token: c.token().to_string() });
    }
    // Avatars are small and many; attached pictures are big and slow. Separate threads so a slow picture never holds up the avatars.
    let cache = VideoCache::default();
    let media = media_loop(&c, out, &stop, load_avatar);
    let media_pictures = media_loop(&c, out, &stop, load_picture);
    let media_direct = spawn_direct_pool(out.clone(), stop.clone());
    let video_cache = cache.clone();
    let media_video = media_loop(&c, out, &stop, move |c, out, key| load_poster(c, out, &video_cache, key));
    let media_emoji = media_loop(&c, out, &stop, load_emoji);
    let play_video = spawn_play_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let sharp = spawn_sharp_thread(c.clone(), out.clone(), stop.clone());
    let pdf = crate::pdf::spawn_thread(c.clone(), out.clone(), stop.clone());
    *sess = Some(Session { client: c, stop, pat, media, media_pictures, media_direct, media_video, media_emoji, sharp, play_video, videos: cache, pdf, pool: Pool::new(POOL_THREADS, POOL_KEPT, POOL_QUEUE), busy: Busy::default() });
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
            WsEvent::ChannelChanged(c) => live(Evt::ChannelsStale(None, None, c, false)),
            WsEvent::ChannelMember(u, t, c, lost) => live(Evt::ChannelsStale(u, t, c, lost)),
            WsEvent::Categories(t) => live(Evt::CatsStale(t)),
            WsEvent::Reconnected => live(Evt::Resync),
            WsEvent::Draft(deleted, d) => live(Evt::DraftLive(deleted, d)),
            WsEvent::AuthFailed => {} // perhaps a gateway's: the `Retry` after it asks
            WsEvent::Viewed(user, times) => live(Evt::ReadThere(user, times)),
            WsEvent::Socket(_) | WsEvent::Tick => {} // for the servers not on screen (`servers_live`)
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

/// Which commands run where; what each does is in `run`. Inline on the one worker thread (so they happen in the order the user gave them, and a
/// later page load never overtakes the read mark or the send before it): `Send`, `EditPost`, `React`, `DeletePost`, `Deleted`, `Posts`, `Thread`,
/// `ThreadPage`, `Sched` (but its list), `Remind`, `Ack`, `Reveal`, `Burn`, `Read`, `SetUnread` (after `Read`), `SetUnreadLast`, `ThreadRead`,
/// `ThreadUnread`, `ConvShow`, `SetCrt`, `Channels`, `MyProps`, `Resolve`, `Locate`, `Dm`, `SetStatus`, `TeamsOrder`, `Join`, `CreateChannel`, `Leave`,
/// `Archive`. Everything else is independent of those and goes through `bg` or `bg_rest`, with its own result event, so a slow server never holds
/// up a send; pictures, videos and PDF pages have their own threads, as do `Upload`, `SaveFile` and a bookmark's file (a big file would hold one
/// of the pool's few threads; at most 3 uploads run at once, see `attach::Slot`). The sign-ins never get here: `worker` hands them to `begin`.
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
    let c = sess.as_ref().ok_or("not logged in")?;
    // everything below answers through a gate that closes at sign-out, so the answers of background threads that outlive the session
    // (uploads, presence, browsing...) are dropped instead of reaching the next sign-in
    let gated = out.gated(&c.stop);
    let out = &gated;
    match cmd {
        Cmd::Account => {
            let pat = c.pat;
            bg(c, out, fail!(; |e| Evt::Err(e)), move |c, out| match load_inner(c, pat, u64::MAX) {
                Ok(a) => a.show(out),
                Err(e) => out.send(Evt::Err(e.to_string())),
            });
        }
        Cmd::EditPost { .. } | Cmd::React { .. } | Cmd::Sched(..) | Cmd::Remind { .. } | Cmd::Ack { .. } | Cmd::Reveal(..) | Cmd::MemberCount(..)
            | Cmd::Burn(..) | Cmd::DeletePost(..) | Cmd::History { .. } | Cmd::Resolve(..) | Cmd::Locate { .. } | Cmd::Deleted { .. } | Cmd::Posts(..)
            | Cmd::Send { .. } | Cmd::Older { .. } | Cmd::Around { .. } | Cmd::Newer { .. } | Cmd::ThreadPage { .. }
            | Cmd::Thread(..) => run::messages(cmd, c, out, ended)?,
        Cmd::Read(..) | Cmd::SetUnread { .. } | Cmd::SetUnreadLast { .. } | Cmd::ThreadRead { .. } | Cmd::ThreadUnread { .. }
            | Cmd::ThreadsList { .. } | Cmd::ThreadInfo { .. } | Cmd::ThreadFollow { .. } | Cmd::ThreadsReadAll(..) => run::unread(cmd, c, out)?,
        Cmd::SearchPosts { .. } | Cmd::Pin { .. } | Cmd::Flag { .. } | Cmd::PinnedList(..) | Cmd::SavedList { .. } | Cmd::DraftsFetch(..)
            | Cmd::DraftSave { .. } | Cmd::Flags => run::lists(cmd, c, out),
        Cmd::Media(..) | Cmd::Sharp(..) | Cmd::PlayVideo { .. } | Cmd::ForgetVideos(..) | Cmd::Pdf(..) | Cmd::SaveFile { .. } | Cmd::ChannelFiles { .. } | Cmd::PostKinds { .. }
            | Cmd::FileText { .. } | Cmd::PublicLink { .. } | Cmd::Upload { .. } => run::files(cmd, c, out),
        Cmd::Typing(..) | Cmd::Complete { .. } | Cmd::CommandList(..) | Cmd::Command { .. } | Cmd::PostAction(..) | Cmd::DialogSubmit { .. }
            | Cmd::DialogLookup { .. } | Cmd::DialogExecute { .. } => run::composing(cmd, c, out),
        Cmd::CustomEmoji | Cmd::Recent | Cmd::SaveRecent(..) | Cmd::EmojiAdd { .. } | Cmd::EmojiDelete(..) => run::emoji(cmd, c, out),
        Cmd::SetCrt(..) | Cmd::Channels(..) | Cmd::Dm(..) | Cmd::DmSearch { .. } | Cmd::DmOpen { .. } | Cmd::Direct(..) | Cmd::BrowseChannels { .. }
            | Cmd::ChanCounts { .. } | Cmd::Join { .. } | Cmd::CreateChannel { .. } | Cmd::Leave { .. } | Cmd::Archive { .. }
            | Cmd::ArchivedChannels { .. } | Cmd::Restore { .. } => run::channels(cmd, c, out)?,
        Cmd::Bookmarks { .. } | Cmd::Rights { .. } | Cmd::Details { .. } | Cmd::Patch { .. } | Cmd::Privacy { .. } | Cmd::AddMember { .. }
            | Cmd::RemoveMember { .. } | Cmd::MemberRole { .. } | Cmd::ConvertGroup { .. } => run::details(cmd, c, out),
        Cmd::ConvShow { .. } | Cmd::Favorite { .. } | Cmd::Mute { .. } | Cmd::NotifyProps { .. } | Cmd::NotifyLoad(..) | Cmd::Cats { .. }
            | Cmd::CatWrite { .. } | Cmd::Favs | Cmd::Away(..) => run::sidebar(cmd, c, out),
        Cmd::TeamUnread | Cmd::TeamMuted(..) | Cmd::TeamsOrder { .. } | Cmd::TeamsRefresh | Cmd::BrowseTeams | Cmd::JoinTeam { .. }
            | Cmd::JoinInvite { .. } | Cmd::LeaveTeam { .. } | Cmd::TeamReq { .. } => run::teams(cmd, c, out),
        Cmd::MemberStatuses(..) | Cmd::CustomStatuses(..) | Cmd::Statuses(..) | Cmd::Search(..) | Cmd::SuggestPeople(..) | Cmd::Profile(..) | Cmd::ProfileSeen(..)
            | Cmd::MayAddTo(..) | Cmd::Users(..) => run::people(cmd, c, out),
        Cmd::SetStatus(..) | Cmd::SetDnd(..) | Cmd::SetCustom(..) | Cmd::ClearCustom | Cmd::Prefs | Cmd::PrefsPut { .. } | Cmd::NotifyPatch { .. }
            | Cmd::MyProps | Cmd::Security(..) | Cmd::PatchMe(..) | Cmd::SetPicture(..) => run::account(cmd, c, out),
        Cmd::AdminAccess | Cmd::AdminUsers { .. } | Cmd::AdminMembers { .. } | Cmd::AdminSpaceWrite(..) | Cmd::AdminUserWrite(..)
            | Cmd::AdminHooks { .. } | Cmd::AdminAccounts { .. } | Cmd::AdminOauth { .. } | Cmd::AdminPlugins { .. } | Cmd::AdminConfig { .. }
            | Cmd::AdminStats { .. } | Cmd::AdminReports { .. } | Cmd::AdminSchemes { .. } | Cmd::AdminTeams { .. }
            | Cmd::AdminChannels { .. } => run::admin(cmd, c, out),
        Cmd::Login { .. } | Cmd::LoginToken { .. } | Cmd::SsoOptions { .. } | Cmd::LoginSso { .. } | Cmd::Resume { .. } | Cmd::Logout | Cmd::Abandon => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
