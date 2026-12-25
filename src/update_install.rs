// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Install a downloaded update and restart into it (spec 072, phase 2b, bead mtl-ff4v.8). Two kinds of install replace themselves: a
//! Developer ID signed macOS app and a Linux AppImage. Everything else (Windows MSI, .deb, unsigned or unwritable copies) is not
//! touched: the banner offers the download instead.
//!
//! `prepare` (on the pool) downloads, checks the signed size and sha256, puts the new program in a private folder next to the old one
//! and checks it there (macOS: Developer ID signature of the same team and bundle id; both: it starts and reports the offered version). Nothing
//! of the running install changes until "Restart to update": `finish`, after the window has closed, checks again, swaps the two by
//! rename and starts the new one; if the swap or the start fails (or the installed copy is no longer the one seen at staging), the old
//! one is left or put back and started, and says so. The old version is kept as `.<name>.previous` until the next update.
// shortcut: a new version that starts and then crashes is not rolled back by itself (the .previous copy is there to restore by hand);
// add a started-up marker if that happens. Windows and .deb could run their installer later; untested there, so they only download.

use crate::update_download::{self, Verified, private_dir};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use update_core::{Asset, Offer};

const WORK: &str = ".matterless-update-";
const MAC_PROGRAM: &str = "Contents/MacOS/matterless";
const CHANGED: &str = "the installed app changed since it was started: restart it first";
const SELF_CHECK_WAIT: Duration = Duration::from_secs(60);
pub const SELF_CHECK: &str = "--self-check";
const CANCELLED: &str = "cancelled";
/// Passed to the old version when it is started again because the install failed.
pub const FAILED_FLAG: &str = "--update-failed";
/// The one line it then shows.
pub const FAILED_LINE: &str = "the app was left as it was";

/// The install that can replace itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The running `.app`, and who signed it: the new one must be signed by the same.
    Mac { app: PathBuf, team: String, id: String },
    AppImage { file: PathBuf },
}

impl Target {
    fn path(&self) -> &Path {
        match self {
            Target::Mac { app, .. } => app,
            Target::AppImage { file } => file,
        }
    }

    fn asset_kind(&self) -> &'static str {
        match self {
            Target::Mac { .. } => "dmg",
            Target::AppImage { .. } => "appimage",
        }
    }

    /// The program inside `root` (a copy shaped like this target).
    fn program(&self, root: &Path) -> PathBuf {
        match self {
            Target::Mac { .. } => root.join(MAC_PROGRAM),
            Target::AppImage { .. } => root.to_path_buf(),
        }
    }
}

static TARGET: OnceLock<Option<Target>> = OnceLock::new();

/// Find out once whether this install can replace itself (runs `codesign`: call off the UI thread).
pub fn probe() {
    TARGET.get_or_init(detect);
}

/// Where this copy's program is installed, without checking that it can be replaced (no subprocess).
fn installed_at(exe: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        bundle_of(exe)
    } else if cfg!(target_os = "linux") {
        appimage_of(exe, std::env::var_os("APPIMAGE").as_deref(), std::env::var_os("APPDIR").as_deref())
    } else {
        None
    }
}

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()?.canonicalize().ok()
}

/// The AppImage file this process runs from, on Linux.
pub fn appimage() -> Option<PathBuf> {
    cfg!(target_os = "linux").then(|| exe().and_then(|e| installed_at(&e)))?
}

/// This process runs from an AppImage (and did not merely inherit another one's `APPIMAGE`).
pub fn is_appimage() -> bool {
    cfg!(target_os = "linux") && exe().and_then(|e| installed_at(&e)).is_some()
}

/// The installed program as it was when this process started: anything else there later was put by someone else.
static AT_START: OnceLock<Identity> = OnceLock::new();

/// Once, at startup of the one running instance: note which program is installed, and (off the UI thread) remove what earlier
/// updates left behind.
pub fn startup() {
    if cfg!(test) {
        return; // it sweeps the user's temp folder
    }
    let at = exe().and_then(|e| installed_at(&e));
    let program = at.as_ref().map(|p| if cfg!(target_os = "macos") { p.join(MAC_PROGRAM) } else { p.clone() });
    if let Some(i) = program.and_then(|p| identity(&p)) {
        let _ = AT_START.set(i);
    }
    std::thread::spawn(move || {
        sweep(&std::env::temp_dir(), "matterless-update-");
        if let Some(dir) = at.as_deref().and_then(Path::parent) {
            sweep(dir, WORK);
        }
    });
}

/// The install to update with a file of `kind`; `None` before `probe` or when this copy cannot replace itself.
pub fn target(kind: &str) -> Option<&'static Target> {
    TARGET.get()?.as_ref().filter(|t| t.asset_kind() == kind)
}

fn detect() -> Option<Target> {
    let at = installed_at(&exe()?)?;
    let t = if cfg!(target_os = "macos") {
        let (id, team) = signer(&at)?;
        check_signature(&at, &team, &id).ok()?; // a development-signed copy would refuse every release
        Target::Mac { app: at, team, id }
    } else {
        Target::AppImage { file: at }
    };
    // the folder it is in must take a new file: not a disk image, not another user's /Applications
    let probe = private_dir(t.path().parent()?, WORK).ok()?;
    let _ = fs::remove_dir(&probe);
    Some(t)
}

/// `X.app` of `X.app/Contents/MacOS/<exe>`; never one run from a mounted image or from Gatekeeper's read-only translocation.
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let shaped = macos.ends_with("Contents/MacOS") && app.extension() == Some(OsStr::new("app"));
    (shaped && !app.starts_with("/Volumes") && !app.components().any(|c| c.as_os_str() == "AppTranslocation")).then(|| app.to_path_buf())
}

/// The AppImage file this process runs from. `APPIMAGE` alone is inherited by programs started from another AppImage, so the running
/// executable must also be inside that runtime's mount (`APPDIR`).
fn appimage_of(exe: &Path, appimage: Option<&OsStr>, appdir: Option<&OsStr>) -> Option<PathBuf> {
    let appdir = PathBuf::from(appdir?).canonicalize().ok()?;
    let file = PathBuf::from(appimage?).canonicalize().ok()?;
    (appdir.parent().is_some() && exe.starts_with(&appdir) && file.is_file()).then_some(file)
}

/// `(bundle id, team id)` of a signed app; `None` when unsigned or ad-hoc signed.
fn signer(app: &Path) -> Option<(String, String)> {
    let out = Command::new("/usr/bin/codesign").args(["-dv", "--verbose=2"]).arg(app).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| parse_signer(&String::from_utf8_lossy(&out.stderr)))?
}

/// Both values go into a code-signing requirement, so only their plain characters are accepted.
fn parse_signer(text: &str) -> Option<(String, String)> {
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
    let id = field("Identifier=")?;
    let team = field("TeamIdentifier=")?;
    let ok = team.len() == 10 && team.bytes().all(|b| b.is_ascii_alphanumeric()) && !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b));
    ok.then(|| (id.to_string(), team.to_string()))
}

fn requirement(team: &str, id: &str) -> String {
    // the two fields mark a Developer ID intermediate and a Developer ID Application leaf
    format!("=anchor apple generic and identifier \"{id}\" and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\"")
}

/// Run a system tool; a failure is one line that says which.
fn run(tool: &str, args: &[&OsStr]) -> Result<(), String> {
    let ok = Command::new(tool).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let name = tool.rsplit('/').next().unwrap_or(tool);
    ok.then_some(()).ok_or_else(|| format!("{name} failed"))
}

fn check_signature(app: &Path, team: &str, id: &str) -> Result<(), String> {
    let req = format!("-R{}", requirement(team, id));
    run("/usr/bin/codesign", &["--verify".as_ref(), "--deep".as_ref(), "--strict".as_ref(), req.as_ref(), app.as_os_str()]).map_err(|_| "the new app is not signed by the same developer".into())
}

/// The new program must start and say it is `version` (so a broken build, a missing library or an older program under a newer name is
/// refused while the old one is still in place). Only ever run on a file that passed the checks above.
fn self_check(program: &Path, version: &str, wait: Duration) -> Result<(), String> {
    let no = || "the new version did not start".to_string();
    let mut child = Command::new(program).arg(SELF_CHECK).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| no())?;
    let end = Instant::now() + wait;
    // read on another thread: a program the new one started can hold the pipe open after it has exited
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(out.take(64)).read_line(&mut line);
            let _ = tx.send(line);
        });
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(no());
            }
        }
    }
    let said = rx.recv_timeout(end.saturating_duration_since(Instant::now())).map_err(|_| no())?;
    (said.trim() == version).then_some(()).ok_or_else(|| "the downloaded program is not the offered version".into())
}

/// A new version, checked and waiting next to the old one. Dropping it removes it.
#[derive(Debug)]
pub struct Staged {
    target: Target,
    pub version: String,
    asset: Asset,
    /// The private folder next to the target, and the new app or file inside it.
    work: PathBuf,
    new: PathBuf,
    /// The installed program as it was at startup.
    seen: Identity,
}

type Identity = (u64, u64, Option<std::time::SystemTime>);

/// Which file is at `path`: inode (Unix), size and modification time.
fn identity(path: &Path) -> Option<Identity> {
    let m = fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&m);
    #[cfg(not(unix))]
    let inode = 0;
    Some((inode, m.len(), m.modified().ok()))
}

/// The program installed at `target` is still the one `seen`.
fn unchanged(target: &Target, seen: Identity) -> Result<(), String> {
    if identity(&target.program(target.path())) == Some(seen) { Ok(()) } else { Err(CHANGED.into()) }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // it can be large, and the drop can happen on the UI thread; if the process ends first, the next start sweeps it
        let work = std::mem::take(&mut self.work);
        std::thread::spawn(move || {
            let _ = fs::remove_dir_all(work);
        });
    }
}

/// Download, check and stage `offer`, which must come from `update::check`. For the pool: it can take minutes.
pub fn prepare(offer: &Offer, cancel: &AtomicBool) -> Result<Staged, String> {
    let target = target(&offer.asset.kind).ok_or("this copy of matterless cannot update itself")?.clone();
    if !update_core::is_newer(env!("CARGO_PKG_VERSION"), &offer.version)? {
        return Err("that version is not newer than this one".into());
    }
    let seen = *AT_START.get().ok_or("this copy of matterless cannot update itself")?;
    unchanged(&target, seen)?; // before the download, not after it
    let file = update_download::download(offer, cancel)?;
    let staged = stage(target, seen, offer, &file, check_signature);
    file.remove();
    let staged = staged?;
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    self_check(&staged.target.program(&staged.new), &staged.version, SELF_CHECK_WAIT)?;
    Ok(staged)
}

fn stage(target: Target, seen: Identity, offer: &Offer, file: &Verified, signature: impl Fn(&Path, &str, &str) -> Result<(), String>) -> Result<Staged, String> {
    // right before use: the download sat in a folder the user's other programs can write
    update_download::recheck(file.path(), &offer.asset)?;
    unchanged(&target, seen)?;
    let disk = |e: std::io::Error| format!("cannot prepare the update: {e}");
    let parent = target.path().parent().ok_or("this copy of matterless cannot update itself")?;
    let work = private_dir(parent, WORK).map_err(disk)?;
    let new = work.join(target.path().file_name().ok_or("this copy of matterless cannot update itself")?);
    let staged = Staged { target, version: offer.version.clone(), asset: offer.asset.clone(), work, new, seen }; // dropped on any error
    match &staged.target {
        Target::Mac { team, id, .. } => {
            copy_from_dmg(file.path(), &staged.work.join("mnt"), &staged.new)?;
            signature(&staged.new, team, id)?;
        }
        Target::AppImage { .. } => {
            fs::copy(file.path(), &staged.new).map_err(disk)?;
            update_download::recheck(&staged.new, &staged.asset)?;
            #[cfg(unix)]
            fs::set_permissions(&staged.new, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(disk)?;
        }
    }
    Ok(staged)
}

fn copy_from_dmg(dmg: &Path, mount: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir(mount).map_err(|e| format!("cannot prepare the update: {e}"))?;
    let args: [&OsStr; 7] = ["attach".as_ref(), "-nobrowse".as_ref(), "-readonly".as_ref(), "-noautoopen".as_ref(), "-mountpoint".as_ref(), mount.as_os_str(), dmg.as_os_str()];
    run("/usr/bin/hdiutil", &args)?;
    let app = mount.join("matterless.app");
    // a link in place of the app would copy whatever it points at
    let copied = if fs::symlink_metadata(&app).is_ok_and(|m| m.is_dir()) { run("/usr/bin/ditto", &[app.as_os_str(), to.as_os_str()]) } else { Err("the disk image has no matterless app".into()) };
    if run("/usr/bin/hdiutil", &["detach".as_ref(), mount.as_os_str()]).is_err() {
        let _ = run("/usr/bin/hdiutil", &["detach".as_ref(), "-force".as_ref(), mount.as_os_str()]);
    }
    copied
}

/// Remove folders an interrupted update left (`<prefix><32 hex>`, a day old at least). Links are never followed.
fn sweep(dir: &Path, prefix: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let ours = name.to_str().and_then(|n| n.strip_prefix(prefix)).is_some_and(|r| r.len() == 32 && r.bytes().all(|b| b.is_ascii_hexdigit()));
        // `DirEntry::metadata` does not follow links
        let old = e.metadata().is_ok_and(|m| m.is_dir() && m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(24 * 3600)));
        if ours && old {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn previous(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.previous"))
}

/// Replace `target` with `new`, keeping the old one at `previous(target)`. A failure leaves `target` as it was. A file is replaced
/// by one rename, so it is never missing; a bundle is a folder and is moved aside first.
fn swap(target: &Path, new: &Path) -> std::io::Result<()> {
    let folder = fs::symlink_metadata(target)?.is_dir(); // fails before anything is removed
    let old = previous(target);
    match fs::symlink_metadata(&old) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(&old)?,
        Ok(_) => fs::remove_file(&old)?,
        Err(_) => {}
    }
    if folder {
        fs::rename(target, &old)?;
        return fs::rename(new, target).inspect_err(|_| {
            let _ = fs::rename(&old, target);
        });
    }
    fs::hard_link(target, &old).or_else(|_| fs::copy(target, &old).map(drop))?; // some file systems have no links
    fs::rename(new, target)
}

/// Put the previous version back (a new bundle goes back to where it was staged).
fn roll_back(target: &Path, staged_at: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(target)?.is_dir() {
        fs::rename(target, staged_at)?;
    }
    fs::rename(previous(target), target)
}

/// Check again, swap, start; on any failure the old version is what is left, and what is started (told that it failed).
fn apply(s: &Staged, check: impl FnOnce(&Staged) -> Result<(), String>, start: impl Fn(&Target, bool) -> Result<(), String>) -> Result<(), String> {
    let done = check(s).and_then(|()| unchanged(&s.target, s.seen)).and_then(|()| swap(s.target.path(), &s.new).map_err(|e| format!("cannot replace the app: {e}"))).and_then(|()| {
        start(&s.target, false).inspect_err(|_| {
            if let Err(e) = roll_back(s.target.path(), &s.new) {
                eprintln!("matterless: could not put the old version back ({e}); it is at {}", previous(s.target.path()).display());
            }
        })
    });
    if done.is_err() {
        let _ = start(&s.target, true);
    }
    done
}

fn check_again(s: &Staged) -> Result<(), String> {
    match &s.target {
        Target::Mac { team, id, .. } => check_signature(&s.new, team, id)?,
        Target::AppImage { .. } => update_download::recheck(&s.new, &s.asset)?,
    }
    self_check(&s.target.program(&s.new), &s.version, SELF_CHECK_WAIT)
}

fn start(t: &Target, failed: bool) -> Result<(), String> {
    let flag: &[&str] = if failed { &[FAILED_FLAG] } else { &[] };
    match t {
        Target::Mac { app, .. } => {
            let mut args: Vec<&OsStr> = vec!["-n".as_ref(), app.as_os_str()];
            if failed {
                args.extend(["--args".as_ref(), OsStr::new(FAILED_FLAG)]);
            }
            run("/usr/bin/open", &args)
        }
        Target::AppImage { file } => Command::new(file).args(flag).spawn().map(drop).map_err(|e| format!("cannot start: {e}")),
    }
}

static PENDING: Mutex<Option<Staged>> = Mutex::new(None);

/// "Restart to update": install when the window has closed (`finish`).
pub fn schedule(s: Staged) {
    *PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s);
}

/// The last thing `main` does, after the window and the single-instance lock are gone.
pub fn finish() {
    if cfg!(test) {
        return; // a test run replaces no program
    }
    let pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(s) = pending {
        if let Err(e) = apply(&s, check_again, start) {
            eprintln!("matterless: the update was not installed: {e}");
        }
        let _ = fs::remove_dir_all(&s.work); // the window is gone: remove it before the process ends
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("matterless-inst-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Scratch(d.canonicalize().unwrap())
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn text(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn offer(kind: &str, bytes: &[u8]) -> Offer {
        use sha2::Digest;
        let sha256 = sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        let url = "https://github.com/tjdownes/matterless/releases/download/v99.0.0/m".into();
        Offer { version: "99.0.0".into(), notes: String::new(), asset: Asset { os: "x".into(), arch: "x".into(), kind: kind.into(), url, sha256, size: bytes.len() as u64 } }
    }

    const NEW: &str = "#!/bin/sh\necho 99.0.0\n";

    fn appimage(d: &Path) -> Staged {
        let file = d.join("m.AppImage");
        fs::write(&file, "old").unwrap();
        let o = offer("appimage", NEW.as_bytes());
        let v = Verified::for_test(&d.join("dl"), NEW.as_bytes());
        let seen = identity(&file).unwrap();
        stage(Target::AppImage { file }, seen, &o, &v, |_, _, _| panic!("no signature on Linux")).unwrap()
    }

    #[test]
    fn a_swap_keeps_the_old_version_and_a_failed_start_puts_it_back() {
        let d = Scratch::new("swap");
        let s = appimage(&d.0);
        let target = d.0.join("m.AppImage");
        let old = d.0.join(".m.AppImage.previous");
        assert_eq!((text(&target), text(&s.new)), ("old".into(), NEW.into()), "staging changes nothing");
        // the new one does not start: the old one is back, and is started and told so
        let started = std::cell::RefCell::new(Vec::new());
        let r = apply(&s, |_| Ok(()), |_, failed| {
            started.borrow_mut().push((text(&target), failed));
            if failed { Ok(()) } else { Err("no".into()) }
        });
        assert!(r.is_err() && text(&target) == "old" && !old.exists());
        assert_eq!(*started.borrow(), [(NEW.to_string(), false), ("old".to_string(), true)]);
    }

    #[cfg(unix)]
    #[test]
    fn a_good_install_replaces_the_file_and_keeps_the_old_one() {
        let d = Scratch::new("good");
        let s = appimage(&d.0);
        let target = d.0.join("m.AppImage");
        // a check that fails right before the swap: nothing moves
        assert!(apply(&s, |_| Err("changed".into()), |_, _| Ok(())).is_err() && text(&target) == "old");
        apply(&s, check_again, |_, _| Ok(())).unwrap();
        assert_eq!((text(&target), text(&d.0.join(".m.AppImage.previous"))), (NEW.into(), "old".into()));
    }

    #[test]
    fn an_app_installed_by_someone_else_meanwhile_is_not_replaced() {
        let d = Scratch::new("changed");
        let s = appimage(&d.0);
        let target = d.0.join("m.AppImage");
        fs::write(&target, "newer, by hand").unwrap();
        assert!(apply(&s, |_| Ok(()), |_, _| Ok(())).is_err() && text(&target) == "newer, by hand");
        // and with nothing installed at all, an earlier .previous is left alone
        let old = d.0.join(".m.AppImage.previous");
        fs::write(&old, "keep").unwrap();
        fs::remove_file(&target).unwrap();
        assert!(swap(&target, &s.new).is_err() && text(&old) == "keep");
    }

    #[test]
    fn a_staged_file_that_changed_is_not_installed_and_dropping_removes_it() {
        let d = Scratch::new("tamper");
        let s = appimage(&d.0);
        fs::write(&s.new, "evl").unwrap();
        assert!(apply(&s, check_again, |_, _| Ok(())).is_err() && text(&d.0.join("m.AppImage")) == "old");
        let work = s.work.clone();
        drop(s);
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            if !work.exists() {
                return;
            }
        }
        panic!("the staged folder is still there");
    }

    #[test]
    fn a_download_that_changed_before_staging_is_refused() {
        let d = Scratch::new("recheck");
        let file = d.0.join("m.AppImage");
        fs::write(&file, "old").unwrap();
        for bytes in [&b"evl"[..], b"newer", b""] {
            let v = Verified::for_test(&d.0.join(format!("dl{}", bytes.len())), bytes);
            let seen = identity(&file).unwrap();
            assert!(stage(Target::AppImage { file: file.clone() }, seen, &offer("appimage", b"new"), &v, |_, _, _| Ok(())).is_err());
            fs::remove_dir_all(d.0.join(format!("dl{}", bytes.len()))).unwrap();
        }
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1, "no folder left behind"); // a refusal here never makes one
    }

    #[test]
    fn a_program_replaced_since_startup_is_not_staged_over() {
        let d = Scratch::new("early");
        let file = d.0.join("m.AppImage");
        fs::write(&file, "old").unwrap();
        let at_start = identity(&file).unwrap();
        fs::write(&file, "newer, by hand").unwrap(); // while the download ran
        let v = Verified::for_test(&d.0.join("dl"), b"new");
        let r = stage(Target::AppImage { file: file.clone() }, at_start, &offer("appimage", b"new"), &v, |_, _, _| Ok(()));
        assert_eq!(r.unwrap_err(), CHANGED);
        assert_eq!(text(&file), "newer, by hand");
    }

    #[test]
    fn only_old_folders_of_ours_are_swept_and_links_are_not_followed() {
        let d = Scratch::new("sweep");
        let keep = d.0.join("keep");
        fs::create_dir(&keep).unwrap();
        let fresh = private_dir(&d.0, WORK).unwrap();
        let old = private_dir(&d.0, WORK).unwrap();
        let other = d.0.join(format!("{WORK}notes"));
        fs::create_dir(&other).unwrap();
        let day = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
        #[cfg(unix)]
        {
            for p in [&old, &other] {
                fs::File::open(p).unwrap().set_modified(day).unwrap();
            }
            std::os::unix::fs::symlink(&keep, d.0.join(format!("{WORK}{}", "a".repeat(32)))).unwrap();
            sweep(&d.0, WORK);
            assert!(!old.exists() && fresh.exists() && other.exists() && keep.exists());
        }
        let _ = (day, keep, fresh, old, other);
    }

    #[test]
    fn a_mac_app_is_only_updated_in_a_place_it_can_stay() {
        let ok = Path::new("/Applications/matterless.app/Contents/MacOS/matterless");
        assert_eq!(bundle_of(ok), Some(PathBuf::from("/Applications/matterless.app")));
        for no in [
            "/Volumes/matterless 1/matterless.app/Contents/MacOS/matterless",
            "/private/var/folders/x/AppTranslocation/1/d/matterless.app/Contents/MacOS/matterless",
            "/Users/a/matterless/target/release/matterless",
            "/Applications/matterless/Contents/MacOS/matterless",
        ] {
            assert_eq!(bundle_of(Path::new(no)), None, "{no}");
        }
    }

    #[test]
    fn an_inherited_appimage_variable_is_not_this_program() {
        let d = Scratch::new("env");
        let (file, mount) = (d.0.join("m.AppImage"), d.0.join("mount"));
        fs::write(&file, "x").unwrap();
        fs::create_dir(&mount).unwrap();
        let (f, m) = (Some(file.as_os_str()), Some(mount.as_os_str()));
        assert_eq!(appimage_of(&mount.join("usr/bin/matterless"), f, m), Some(file.clone()));
        assert_eq!(appimage_of(Path::new("/usr/bin/matterless"), f, m), None);
        assert_eq!(appimage_of(&mount.join("matterless"), f, None), None);
        assert_eq!(appimage_of(&mount.join("matterless"), None, m), None);
        assert_eq!(appimage_of(&mount.join("matterless"), f, Some("/".as_ref())), None);
    }

    #[test]
    fn only_a_team_signed_identity_is_accepted() {
        let good = "Executable=/x\nIdentifier=io.github.tjdownes.matterless\nTeamIdentifier=ABCDE12345\n";
        assert_eq!(parse_signer(good), Some(("io.github.tjdownes.matterless".into(), "ABCDE12345".into())));
        for bad in ["Identifier=a\nTeamIdentifier=not set\n", "Identifier=a\" or anchor apple\nTeamIdentifier=ABCDE12345\n", "TeamIdentifier=ABCDE12345\n", "Identifier=a\n"] {
            assert_eq!(parse_signer(bad), None, "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_new_program_must_answer_with_the_offered_version() {
        use std::os::unix::fs::PermissionsExt;
        let d = Scratch::new("check");
        let script = |name: &str, body: &str| {
            let p = d.0.join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let wait = Duration::from_secs(10);
        assert_eq!(self_check(&script("ok", "[ \"$1\" = --self-check ] && echo 1.2.3"), "1.2.3", wait), Ok(()));
        assert!(self_check(&script("old", "echo 1.0.0"), "1.2.3", wait).is_err());
        assert!(self_check(&script("fail", "echo 1.2.3; exit 1"), "1.2.3", wait).is_err());
        assert!(self_check(&script("hang", "exec sleep 30"), "1.2.3", Duration::from_millis(200)).is_err());
        // something it started keeps the pipe open: still bounded
        let began = Instant::now();
        assert_eq!(self_check(&script("child", "echo 1.2.3; sleep 30 &"), "1.2.3", wait), Ok(()));
        assert!(self_check(&script("mute", "sleep 30 &"), "1.2.3", Duration::from_millis(300)).is_err());
        assert!(began.elapsed() < wait);
        assert!(self_check(&d.0.join("missing"), "1.2.3", wait).is_err());
    }

    /// A real disk image: mounted, copied, detached. The signature check is stood in for (tests sign nothing).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_disk_image_is_staged_and_a_bad_signature_leaves_the_app_alone() {
        let d = Scratch::new("dmg");
        let src = d.0.join("src/matterless.app/Contents/MacOS");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("matterless"), "new").unwrap();
        let dmg = d.0.join("m.dmg");
        run("/usr/bin/hdiutil", &["create".as_ref(), "-srcfolder".as_ref(), d.0.join("src").as_os_str(), "-format".as_ref(), "UDZO".as_ref(), dmg.as_os_str()]).unwrap();
        let bytes = fs::read(&dmg).unwrap();
        let app = d.0.join("Apps/matterless.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::write(app.join("Contents/MacOS/matterless"), "old").unwrap();
        let t = Target::Mac { app: app.clone(), team: "ABCDE12345".into(), id: "x".into() };
        let v = Verified::for_test(&d.0.join("dl"), &bytes);
        let o = offer("dmg", &bytes);
        let seen = identity(&app.join(MAC_PROGRAM)).unwrap();
        // the real check refuses an unsigned app, and nothing is left next to the old one
        assert!(stage(t.clone(), seen, &o, &v, check_signature).is_err());
        for _ in 0..200 {
            if fs::read_dir(d.0.join("Apps")).unwrap().count() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_dir(d.0.join("Apps")).unwrap().count(), 1);
        let s = stage(t, seen, &o, &v, |_, _, _| Ok(())).unwrap();
        assert_eq!(text(&s.target.program(&s.new)), "new");
        apply(&s, |_| Ok(()), |_, _| Ok(())).unwrap();
        assert_eq!(text(&app.join("Contents/MacOS/matterless")), "new");
        assert!(d.0.join("Apps/.matterless.app.previous").is_dir());
    }
}
