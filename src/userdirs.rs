// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The user's folders, asked of the system here and nowhere else (`clippy.toml` refuses it elsewhere). A test run gets folders of its own
//! under the temp folder instead, so no test can read, change, lock or delete what belongs to the person who runs it.
#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

#[cfg(not(test))]
fn real_or_scratch(real: impl Fn() -> Option<PathBuf>, _name: &str) -> Option<PathBuf> {
    real()
}

#[cfg(test)]
fn real_or_scratch(_real: impl Fn() -> Option<PathBuf>, name: &str) -> Option<PathBuf> {
    let dir = scratch().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

#[cfg(test)]
const SCRATCH: &str = "matterless-testuser-";

#[cfg(test)]
fn is_old(t: std::time::SystemTime) -> bool {
    t.elapsed().is_ok_and(|age| age > std::time::Duration::from_secs(24 * 3600))
}

/// This test process's own folder (owner only). shortcut: left behind at the end (a static is never dropped); a run a day later removes it.
#[cfg(test)]
fn scratch() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let temp = std::env::temp_dir();
        for e in std::fs::read_dir(&temp).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(SCRATCH)) {
            if e.metadata().and_then(|m| m.modified()).is_ok_and(is_old) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let d = temp.join(format!("{SCRATCH}{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d); // an earlier run with this process id
        make_private(&d).unwrap(); // a folder someone else put there is an error
        d
    })
}

/// Make this one folder, readable by the owner only. Not recursive: an existing folder or link is an error.
pub fn make_private(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

#[cfg_attr(windows, allow(dead_code))] // (a login item is in the registry there, and files have no owner id)
pub fn home() -> Option<PathBuf> {
    real_or_scratch(dirs::home_dir, "home")
}

pub fn config() -> Option<PathBuf> {
    real_or_scratch(dirs::config_dir, "config")
}

pub fn cache() -> Option<PathBuf> {
    real_or_scratch(dirs::cache_dir, "cache")
}

/// Where "Save" puts files.
pub fn downloads() -> Option<PathBuf> {
    real_or_scratch(|| dirs::download_dir().or_else(|| dirs::home_dir().map(|h| h.join("Downloads"))), "downloads")
}

/// Where per-user programs are installed on Windows.
pub fn data_local() -> Option<PathBuf> {
    real_or_scratch(dirs::data_local_dir, "data_local")
}

/// For the single-instance lock: gone after a restart where the system has such a folder.
#[cfg_attr(target_os = "macos", allow(dead_code))] // (`instance` is not used there)
pub fn runtime() -> Option<PathBuf> {
    real_or_scratch(|| dirs::runtime_dir().or_else(dirs::data_local_dir), "runtime")
}

/// The temp folder, where the app sweeps up what its earlier runs left (a running app's opened files are there too).
pub fn temp() -> PathBuf {
    real_or_scratch(|| Some(std::env::temp_dir()), "temp").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, Cmd, api, attach, autostart, desktop, files, instance, notify, signin_window, spell, store, testhttp, update};
    use eframe::egui;
    use std::path::Path;
    use std::time::{Duration, Instant, SystemTime};

    /// Path, size, time of the last change.
    type Seen = (PathBuf, u64, SystemTime);

    /// The app's places in the real user's folders with size and time of what is in them. Looked at only, never opened. Of Downloads only
    /// the folder itself: listing it makes macOS ask for permission.
    fn real_files() -> Vec<Seen> {
        let ours = [dirs::config_dir(), dirs::cache_dir(), dirs::cache_dir().map(|d| d.join("matterless/paste")), dirs::data_local_dir(), dirs::runtime_dir()];
        let ours = ours.into_iter().flatten().map(|d| if d.ends_with("paste") { d } else { d.join("matterless") });
        let login = if cfg!(target_os = "macos") { dirs::home_dir().map(|h| h.join("Library/LaunchAgents")) } else { dirs::config_dir().map(|c| c.join("autostart")) };
        let mut all: Vec<PathBuf> = ours.chain(login).flat_map(|d| std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).chain([d]).collect::<Vec<_>>()).collect();
        all.extend(dirs::download_dir());
        all.sort();
        look(all)
    }

    /// The app's old entries in the real temp folder (other test runs add and remove new ones all the time, and old scratch folders).
    fn old_in_temp() -> Vec<Seen> {
        let ours = |n: &str| n.starts_with("matterless-") && !n.starts_with(SCRATCH);
        let all = std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten().filter(|e| ours(&e.file_name().to_string_lossy()));
        look(all.map(|e| e.path()).collect()).into_iter().filter(|s| is_old(s.2)).collect()
    }

    fn look(all: Vec<PathBuf>) -> Vec<Seen> {
        all.into_iter().filter_map(|p| std::fs::symlink_metadata(&p).ok().and_then(|m| Some((p, m.len(), m.modified().ok()?)))).collect()
    }

    /// Something for a clean-up to find.
    fn plant(p: PathBuf) -> PathBuf {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::File::create(&p).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800)).unwrap(); // 2020
        p
    }

    fn in_scratch(p: &Path) -> bool {
        p.starts_with(scratch())
    }

    #[test]
    fn a_test_run_has_folders_of_its_own() {
        for d in [home(), config(), cache(), downloads(), data_local(), runtime(), Some(temp())] {
            assert!(d.as_deref().is_some_and(in_scratch), "{d:?}");
        }
        assert!(files::downloads_dir().is_some_and(|d| in_scratch(&d)));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(scratch()).unwrap().permissions()) & 0o777, 0o700);
    }

    #[test]
    fn a_test_run_reaches_nothing_else_of_the_user() {
        assert_eq!(store::storage(), store::Storage::Off);
        assert!(attach::clipboard_files().is_empty());
        assert!(signin_window::helper().is_none());
        assert!(spell::unavailable().is_some(), "the system's spell checker, which learns words");
        assert!(update::check("").unwrap_err().contains("test run"));
        #[cfg(target_os = "linux")]
        assert!(crate::launcher::bus().is_none());
        let (tx, rx) = std::sync::mpsc::channel();
        attach::pick(&egui::Context::default(), &tx, attach::Dest::Emoji);
        assert_eq!(rx.recv().unwrap().result, Ok(vec![]), "no dialog");
    }

    /// Signs in to a server on this computer as the real app does (not in demo mode), and does whatever leaves something behind.
    fn session() {
        let url = testhttp::serve(usize::MAX, |r| {
            let list = r.line.contains("/teams") || r.line.contains("/preferences") || r.line.contains("/emoji");
            testhttp::answer(200, if r.line.ends_with("/users/me") { r#"{"id":"u1","username":"tj"}"# } else if list { "[]" } else { "{}" })
        });
        // the clean-ups of the start, here once more and waited for (`App::new` leaves one to a thread)
        let old = [plant(cache().unwrap().join("matterless/paste/old.png")), plant(downloads().unwrap().join(".matterless-1-1.part"))];
        attach::clean_stale();
        files::sweep_stale();
        assert!(!old.iter().any(|p| p.exists()), "they look in the scratch folders");

        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        app.login.stay = true;
        let (start, mut retry) = (Instant::now(), Instant::now());
        while !app.logged_in || app.server.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(30), "not signed in: {}", app.status);
            // another test's newer attempt cancels this one, as the number is the process's: with an error, or without a word at its very end
            if !app.login.busy || Instant::now() >= retry {
                retry = Instant::now() + Duration::from_secs(2);
                app.login.busy = true;
                let attempt = app.next_gen();
                app.cmd(Cmd::LoginToken { url: url.clone(), token: "t".into(), attempt });
            }
            app.drain();
            std::thread::sleep(Duration::from_millis(5));
        }

        app.settings.tray = true;
        app.config(&url).save().unwrap();
        app.tray_tick(&ctx);
        assert!(app.status.contains("a test run shows no icon"), "{}", app.status);
        desktop::set_badge("3");
        assert!(!notify::show("title".into(), "body".into(), true, || ()));
        autostart::set(true).unwrap();
        autostart::set(false).unwrap();
        assert!(matches!(instance::start(None, |_| ()), instance::Start::Primary(_)));

        let mut out = ctx.run_ui(Default::default(), |ui| ui.ctx().copy_text("copied".into()));
        out.textures_delta.clear();
        assert!(matches!(&out.platform_output.commands[..], [egui::OutputCommand::CopyText(t)] if t == "copied"), "only eframe, which no test runs, puts it on the clipboard");

        let (tx, rx) = std::sync::mpsc::channel();
        attach::paste(&ctx, &tx, attach::Dest::Emoji, std::sync::Arc::new(egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK])));
        let pasted = rx.recv().unwrap().result.unwrap().remove(0);
        assert!(in_scratch(&pasted) && pasted.exists());
        attach::forget(&pasted);

        let (saved, _) = files::download(&api::Client::from_token(&url, "t").unwrap(), &files::Saving::of("f1"), "a.txt", None).unwrap();
        assert!(in_scratch(&saved) && saved.exists());
        for r in [files::open_with_system(&saved), files::reveal(&saved)] {
            assert!(r.unwrap_err().to_string().contains("test run"));
        }

        app.sign_out();
        eframe::App::on_exit(&mut app);
    }

    /// The real app or another program may write there meanwhile, so only a change in each of three rounds fails. But a clean-up deletes once:
    /// something old that vanished fails in any round (a running app does that only when it starts).
    #[test]
    fn a_whole_session_leaves_the_users_files_alone() {
        let quiet = (0..3).any(|_| {
            let (before, temp) = (real_files(), old_in_temp());
            std::thread::spawn(session).join().unwrap(); // a thread that no demo test has used (`store::set_demo`)
            let gone: Vec<_> = before.iter().chain(&temp).filter(|s| is_old(s.2) && std::fs::symlink_metadata(&s.0).is_err()).collect();
            assert!(gone.is_empty(), "a test run deleted the user's own files: {gone:?}");
            real_files() == before
        });
        assert!(quiet, "a test run changed the user's own files (or something else did, three times in a row)");
    }
}
