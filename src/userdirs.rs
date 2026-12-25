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

/// This test process's own folder. shortcut: left behind at the end (a static is never dropped); the system empties its temp folder.
#[cfg(test)]
fn scratch() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("matterless-testuser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d); // an earlier run with this process id
        d
    })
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

    /// The app's places in the real user's folders with size and time of what is in them. Looked at only, never opened. Of Downloads only
    /// the folder itself: listing it makes macOS ask for permission.
    fn real_files() -> Vec<(PathBuf, u64, SystemTime)> {
        let ours = [dirs::config_dir(), dirs::cache_dir(), dirs::cache_dir().map(|d| d.join("matterless/paste")), dirs::data_local_dir(), dirs::runtime_dir()];
        let ours = ours.into_iter().flatten().map(|d| if d.ends_with("paste") { d } else { d.join("matterless") });
        let login = if cfg!(target_os = "macos") { dirs::home_dir().map(|h| h.join("Library/LaunchAgents")) } else { dirs::config_dir().map(|c| c.join("autostart")) };
        let mut all: Vec<PathBuf> = ours.chain(login).flat_map(|d| std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).chain([d]).collect::<Vec<_>>()).collect();
        all.extend(dirs::download_dir());
        all.sort();
        all.into_iter().filter_map(|p| std::fs::symlink_metadata(&p).ok().and_then(|m| Some((p, m.len(), m.modified().ok()?)))).collect()
    }

    fn in_scratch(p: &Path) -> bool {
        p.starts_with(scratch())
    }

    #[test]
    fn a_test_run_has_folders_of_its_own() {
        for d in [home(), config(), cache(), downloads(), runtime(), Some(temp())] {
            assert!(d.as_deref().is_some_and(in_scratch), "{d:?}");
        }
        assert!(files::downloads_dir().is_some_and(|d| in_scratch(&d)));
    }

    #[test]
    fn a_test_run_reaches_nothing_else_of_the_user() {
        assert_eq!(store::storage(), store::Storage::Off);
        assert!(attach::clipboard_files().is_empty());
        assert!(signin_window::helper().is_none());
        assert!(spell::unavailable().is_some(), "the system's spell checker, which learns words");
        assert!(update::check().unwrap_err().contains("test run"));
        #[cfg(target_os = "linux")]
        assert!(crate::launcher::bus().is_none());
        let (tx, rx) = std::sync::mpsc::channel();
        attach::pick(&egui::Context::default(), &tx, attach::Dest::Emoji, 0);
        assert_eq!(rx.recv().unwrap().result, Ok(vec![]), "no dialog");
    }

    /// Signs in to a server on this computer as the real app does (not in demo mode), and does whatever leaves something behind.
    fn session() {
        let url = testhttp::serve(usize::MAX, |r| {
            let list = r.line.contains("/teams") || r.line.contains("/preferences") || r.line.contains("/emoji");
            testhttp::answer(200, if r.line.ends_with("/users/me") { r#"{"id":"u1","username":"tj"}"# } else if list { "[]" } else { "{}" })
        });
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        app.stay = true;
        let end = Instant::now() + Duration::from_secs(30);
        while !app.logged_in || app.server.is_empty() {
            assert!(Instant::now() < end, "not signed in: {}", app.status);
            if !app.busy {
                // (again when another test's sign-in replaced this one: the newest attempt is the process's)
                app.busy = true;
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
        attach::paste(&ctx, &tx, attach::Dest::Emoji, 0, std::sync::Arc::new(egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK])));
        let pasted = rx.recv().unwrap().result.unwrap().remove(0);
        assert!(in_scratch(&pasted) && pasted.exists());
        attach::forget(&pasted);

        let (saved, _) = files::download(&api::Client::from_token(&url, "t").unwrap(), "f1", "a.txt", None, false).unwrap();
        assert!(in_scratch(&saved) && saved.exists());
        for r in [files::open_with_system(&saved), files::reveal(&saved)] {
            assert!(r.unwrap_err().to_string().contains("test run"));
        }

        app.sign_out();
        eframe::App::on_exit(&mut app);
    }

    /// shortcut: the real app or another program may write there meanwhile, so only a change in each of three rounds fails; something a
    /// round does once per process is left to the two tests above.
    #[test]
    fn a_whole_session_leaves_the_users_files_alone() {
        let quiet = (0..3).any(|_| {
            let before = real_files();
            std::thread::spawn(session).join().unwrap(); // a thread that no demo test has used (`store::set_demo`)
            real_files() == before
        });
        assert!(quiet, "a test run changed the user's own files (or something else did, three times in a row)");
    }
}
