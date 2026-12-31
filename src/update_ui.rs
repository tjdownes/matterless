// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The update check in the app (spec 072, phase 2a/2b): when to run it, what to do with the answer, the banner and the About lines.
//! Where this copy can replace itself (`update_install`) the button installs; elsewhere "Download" opens the file in the browser.

use super::*;
use crate::update::Install;
use std::sync::atomic::{AtomicBool, Ordering};
use update_core::{Answer, Offer};

/// What the banner or About asked for.
enum Act {
    Whats,
    Download,
    Install,
    Cancel,
    Restart,
    Later,
    Skip,
}

/// `found` is what is offered now. What was downloading or staged for a release that is gone or has been replaced is dropped; so is an older failure.
fn replace_found(u: &mut update::State, manual: bool, found: Option<Offer>) {
    let stale = match &u.install {
        Install::Ready(s) => found.as_ref().is_none_or(|o| o.version != s.version),
        Install::Opened { version, .. } => manual || found.as_ref().is_none_or(|o| o.version != *version),
        Install::Busy(job) if found.as_ref().is_none_or(|o| Some(&o.version) != u.found.as_ref().map(|f| &f.version)) => {
            job.store(true, Ordering::Relaxed);
            true
        }
        // asking by hand is how a failed install is tried again
        Install::Failed(_) => manual || u.found.is_some() && u.found.as_ref().map(|o| &o.version) != found.as_ref().map(|o| &o.version),
        _ => false,
    };
    if stale {
        u.install = Install::Idle;
    }
    u.found = found;
}

impl update::State {
    /// What the banner and About show: a line and its button, or nothing when there is nothing to do.
    fn step(&self) -> Option<(String, Option<(&'static str, Act)>)> {
        Some(match &self.install {
            Install::Busy(_) => ("Downloading and checking the update…".to_string(), None),
            Install::Ready(s) => (format!("matterless {} is ready to install", s.version), Some(("Restart to update", Act::Restart))),
            Install::Opened { file, .. } => (format!("Install {file} from your Downloads folder, in the window that opens or with sudo apt install, then restart matterless"), None),
            Install::Failed(why) => (format!("Could not install the update: {why}"), self.found.as_ref().map(|_| ("Download", Act::Download))),
            Install::Idle => {
                let o = self.found.as_ref()?;
                let button = if update_install::target(&o.asset.kind).is_some() { ("Install update", Act::Install) } else { ("Download", Act::Download) };
                (format!("matterless {} is available", o.version), Some(button))
            }
        })
    }
}

impl App {
    /// Before every frame: start the automatic check when it is due and ask egui to wake up for the next one (one timer, no polling).
    /// shortcut: `Instant` does not count the time a laptop sleeps, so after a sleep the next check is late by that long.
    pub(crate) fn update_tick(&mut self, ctx: &egui::Context) {
        let Some(at) = self.update.next_at else { return };
        if self.demo.is_some() || self.settings.no_update_check || !self.update.active {
            return;
        }
        let now = std::time::Instant::now();
        if now >= at && !self.update.checking {
            self.update.checking = true;
            self.update.next_at = Some(now + std::time::Duration::from_secs(update::INTERVAL));
            worker::check_for_updates(&self.events, false, self.update.seen.clone());
        } else if now < at {
            ctx.request_repaint_after(at - now);
        }
    }

    /// The "Check for updates" button of About.
    pub(crate) fn start_update_check(&mut self) {
        if self.update.checking {
            return;
        }
        self.update.line = if self.demo.is_some() {
            "Demo mode: no network.".into()
        } else if !self.update.active {
            "Update checks are not set up in this build (no update key).".into()
        } else {
            self.update.checking = true;
            self.update.manual = true;
            worker::check_for_updates(&self.events, true, self.update.seen.clone());
            "Checking…".into()
        };
    }

    /// The check ended. A failure of an automatic check is silent (it is tried again in an hour); a manual one ends in one clear line.
    pub(crate) fn on_update(&mut self, manual: bool, result: Result<Answer, String>) {
        let manual = manual || std::mem::take(&mut self.update.manual);
        let u = &mut self.update;
        u.checking = false;
        let wait = |secs: u64| Some(std::time::Instant::now() + std::time::Duration::from_secs(secs));
        match result {
            Ok(Answer { published_at, newer, offer: mut found }) => {
                u.seen = published_at; // also when it offers nothing: what was signed before it, a withdrawn release say, is never offered again
                (u.last_check, u.next_at) = (crate::store::unix_now(), wait(update::INTERVAL));
                u.line = match &found {
                    Some(o) => format!("matterless {} is available.", o.version), // (also of a skipped one)
                    None if newer => "No newer version for this system.".into(),
                    None => "You have the newest version.".into(),
                };
                if let Some(o) = &found {
                    if manual {
                        u.skipped.clear(); // asking for it by hand shows it again
                        u.dismissed = false;
                    } else if o.version == u.skipped {
                        found = None;
                    }
                }
                u.dismissed = u.dismissed && found.as_ref().map(|o| &o.version) == u.found.as_ref().map(|o| &o.version); // a newer find shows again
                replace_found(u, manual, found);
                self.save_update_prefs();
            }
            Err(e) => {
                u.next_at = wait(update::RETRY);
                if e == update_core::OLDER {
                    replace_found(u, manual, None); // what was offered is no longer the newest release: it may have been withdrawn
                }
                if manual {
                    u.line = update::failure_line(&e);
                }
            }
        }
    }

    /// "Install update" ended. The answer of a cancelled or replaced request is dropped (and with it what it staged).
    pub(crate) fn on_update_staged(&mut self, job: Arc<AtomicBool>, result: Result<Install, String>) {
        if !matches!(&self.update.install, Install::Busy(current) if Arc::ptr_eq(current, &job)) {
            return;
        }
        self.update.dismissed = false;
        self.update.install = match result {
            Ok(done) => done,
            Err(e) => Install::Failed(clean_to(&e, 160)),
        };
    }

    /// `last_check`, the skipped version and `seen` go to the config file: through the app's own state when signed in, and as a change of the
    /// file's three fields when signed out (the app's state then has no server, which must not replace the saved one).
    fn save_update_prefs(&mut self) {
        let saved = if self.server.is_empty() {
            let mut c = Config::load();
            (c.last_check, c.skipped_version, c.update_seen) = (self.update.last_check, self.update.skipped.clone(), self.update.seen.clone());
            c.save()
        } else {
            self.config(&self.server).save()
        };
        if let Err(e) = saved {
            crate::store::debug(|| e); // not worth a status line: the check just runs again next time
        }
    }

    fn do_update_act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::Cancel => {
                if let Install::Busy(job) = std::mem::take(&mut self.update.install) {
                    job.store(true, Ordering::Relaxed);
                }
                return;
            }
            Act::Restart => {
                if !self.leave_admin(false) { // (the app closes: nothing gets seen)
                    return; // something typed there: it asks first
                }
                if let Install::Ready(s) = std::mem::take(&mut self.update.install) {
                    update_install::schedule(*s);
                    self.tray.signals.quit(ctx);
                }
                return;
            }
            Act::Later => {
                self.update.dismissed = true;
                return;
            }
            _ => {}
        }
        let Some(o) = self.update.found.clone() else { return };
        match act {
            Act::Whats => ctx.open_url(egui::OpenUrl::new_tab(update::release_page(&o.version))),
            Act::Download => {
                // a Linux copy that is neither the AppImage nor the .deb (built from source) picks its own file from the release page
                let other = cfg!(target_os = "linux") && o.asset.kind == "appimage" && !update_install::is_appimage();
                ctx.open_url(egui::OpenUrl::new_tab(if other { update::release_page(&o.version) } else { update::download_page(&o) }));
            }
            Act::Install if self.demo.is_none() => {
                let job = Arc::new(AtomicBool::new(false));
                self.update.install = Install::Busy(job.clone());
                worker::install_update(&self.events, o, job);
            }
            Act::Skip => {
                self.update.skipped = o.version;
                self.update.found = None;
                self.update.install = Install::Idle;
                self.save_update_prefs();
            }
            Act::Install | Act::Cancel | Act::Restart | Act::Later => {}
        }
    }

    /// The quiet bar under the title: the newest version, what's new, install or download, later, skip; then how the install goes. No
    /// animation, no repaint of its own.
    pub(crate) fn update_banner(&mut self, ui: &mut egui::Ui) {
        let u = &self.update;
        // a running download stays visible (with its Cancel); the rest can be put away
        let busy = matches!(u.install, Install::Busy(_));
        if (u.dismissed || self.settings.no_update_check) && !busy {
            return;
        }
        let found = u.found.as_ref();
        let Some((title, button)) = u.step() else { return };
        let idle = matches!(u.install, Install::Idle);
        let mut act = None;
        let p = pal();
        egui::Panel::top("update").exact_size(44.0).resizable(false).frame(egui::Frame::new().fill(p.panel.lerp_to_gamma(p.accent, 0.14)).stroke(Stroke::new(1.0, p.panel.lerp_to_gamma(p.accent, 0.5))).inner_margin(egui::Margin::symmetric(12, 0))).show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some((label, a)) = button
                    && crate::kit::primary(ui, label, true)
                {
                    act = Some(a);
                }
                let mut link = |ui: &mut egui::Ui, label: &str, a: Act| {
                    if ui.link(RichText::new(label).color(p.muted)).clicked() {
                        act = Some(a);
                    }
                };
                if busy {
                    link(ui, "Cancel", Act::Cancel);
                } else {
                    if idle {
                        link(ui, "Skip this version", Act::Skip);
                    }
                    link(ui, "Later", Act::Later);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let r = ui.add(egui::Label::new(RichText::new(title).size(13.0).strong().color(p.text)).truncate());
                    a11y::live(&r, ui.ctx(), egui::accesskit::Live::Polite);
                    let Some(o) = found.filter(|_| idle) else { return };
                    let link = ui.link(RichText::new("What's new").color(p.accent));
                    // the tooltip text is built only while it is shown (the notes can be long)
                    if link.on_hover_ui(|ui| {
                        for l in o.notes.lines().map(|l| clean_to(l, 120)).filter(|l| !l.is_empty()).take(6) {
                            ui.label(l);
                        }
                    }).clicked() {
                        act = Some(Act::Whats);
                    }
                });
            });
        });
        if let Some(a) = act {
            self.do_update_act(ui.ctx(), a);
        }
    }

    /// The update lines of About; true when "Check for updates" was pressed.
    /// The signed-out screen and "off in Settings" have no banner, so the button to install or download is here too.
    pub(crate) fn about_update_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let u = &self.update;
        let mut check = false;
        crate::kit::section_header(ui, "Updates");
        ui.horizontal(|ui| {
            let shown = if !u.active { "off in this build (no update key)".to_string() } else if self.settings.no_update_check { "off (Settings > Advanced)".to_string() } else {
                let signed = u.seen.get(..10).map(|day| format!("; update information signed {day}")).unwrap_or_default();
                format!("last checked {}{signed}", update::age(u.last_check, crate::store::unix_now()))
            };
            ui.label(RichText::new(shown).size(12.5).color(pal().body));
        });
        let step = u.step().filter(|_| !u.checking); // its title says what "matterless X is available." says
        let busy = matches!(u.install, Install::Busy(_));
        // as high as a button from the start, so that the words beside one are centred on it
        ui.spacing_mut().interact_size.y = crate::kit::CONTROL_H;
        ui.horizontal(|ui| {
            check = crate::kit::secondary(ui, "Check for updates", !u.checking);
            if step.is_none() && !u.line.is_empty() {
                ui.label(RichText::new(&u.line).size(12.5).color(pal().body));
            }
        });
        let Some((title, button)) = step else { return check };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).size(12.5).color(pal().body));
            let act = match button {
                Some((label, act)) => crate::kit::primary(ui, label, true).then_some(act),
                None => (busy && crate::kit::secondary(ui, "Cancel", true)).then_some(Act::Cancel),
            };
            if let Some(act) = act {
                self.do_update_act(ui.ctx(), act);
            }
        });
        check
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(v: &str) -> Offer {
        let (os, arch) = update::system();
        let asset = update_core::Asset { os: os.into(), arch: arch.into(), kind: "dmg".into(), url: format!("https://github.com/tjdownes/matterless/releases/download/v{v}/m.dmg"), sha256: "ab".repeat(32), size: 3 };
        Offer { version: v.into(), notes: "Fixes".into(), asset }
    }

    fn found(v: &str) -> Answer {
        Answer { published_at: format!("2026-12-21T10:00:00Z {v}"), newer: true, offer: Some(offer(v)) }
    }

    fn nothing(newer: bool) -> Answer {
        Answer { published_at: "2026-12-22T10:00:00Z".into(), newer, offer: None }
    }

    fn app() -> App {
        demo::app(&egui::Context::default(), "main")
    }

    #[test]
    fn step_names_the_line_and_the_button_of_each_state() {
        let mut a = app();
        assert!(a.update.step().is_none());
        a.update.found = Some(offer("0.9.0"));
        let (t, b) = a.update.step().unwrap();
        assert!(t.contains("0.9.0") && b.is_some());
        a.update.install = Install::Failed("no room".into());
        assert!(a.update.step().is_some_and(|(t, b)| t.contains("no room") && matches!(b, Some((_, Act::Download)))));
        a.update.found = None;
        assert!(a.update.step().is_some_and(|(_, b)| b.is_none()));
        a.update.install = Install::Busy(Default::default());
        assert!(a.update.step().is_some_and(|(_, b)| b.is_none()));
    }

    #[test]
    fn a_found_version_shows_until_skipped_and_a_skip_survives_an_automatic_check() {
        let mut a = app();
        a.on_update(false, Ok(found("0.9.0")));
        assert_eq!(a.update.found.as_ref().map(|o| o.version.as_str()), Some("0.9.0"));
        assert!(a.update.last_check > 0 && a.update.next_at.is_some() && !a.update.checking);
        a.do_update_act(&egui::Context::default(), Act::Skip);
        assert!(a.update.found.is_none() && a.update.skipped == "0.9.0");
        a.on_update(false, Ok(found("0.9.0"))); // the same version again: still skipped
        assert!(a.update.found.is_none());
        assert_eq!((a.config("s").update_seen, a.update.line.as_str()), (found("0.9.0").published_at, "matterless 0.9.0 is available."));
        a.on_update(false, Ok(found("0.9.1"))); // a newer one is not
        assert!(a.update.found.is_some());
        a.update.skipped = "0.9.1".into();
        a.on_update(true, Ok(found("0.9.1"))); // asking by hand shows it and forgets the skip
        assert!(a.update.found.is_some() && a.update.skipped.is_empty());
        a.on_update(false, Ok(nothing(false))); // up to date now (installed by hand)
        assert!(a.update.found.is_none());
        assert_eq!(a.config("s").update_seen, nothing(false).published_at, "kept for the replay check, also when nothing was offered");
    }

    #[test]
    fn later_hides_until_a_newer_version_turns_up() {
        let mut a = app();
        a.on_update(false, Ok(found("0.9.0")));
        a.do_update_act(&egui::Context::default(), Act::Later);
        assert!(a.update.dismissed);
        a.on_update(false, Ok(found("0.9.0")));
        assert!(a.update.dismissed, "the same version stays dismissed");
        a.on_update(false, Ok(found("0.9.2")));
        assert!(!a.update.dismissed);
    }

    #[test]
    fn a_failed_automatic_check_is_silent_and_a_manual_one_says_why() {
        let mut a = app();
        a.on_update(false, Err("the update server answered 503".into()));
        assert!(a.update.line.is_empty() && a.update.last_check == 0 && a.update.next_at.is_some());
        a.update.manual = true;
        a.on_update(false, Err("the update server answered 503".into()));
        assert_eq!(a.update.line, "Could not check for updates: the update server answered 503");
        assert_eq!(a.update.last_check, 0, "a failure is not a check");
    }

    #[test]
    fn a_newer_version_that_is_not_for_this_system_is_an_answer_not_a_failure() {
        for (result, line) in [(nothing(false), "You have the newest version."), (nothing(true), "No newer version for this system.")] {
            let mut a = app();
            a.on_update(false, Ok(found("0.9.0")));
            a.update.last_check = 0;
            a.on_update(true, Ok(result));
            assert_eq!(a.update.line, line);
            assert!(a.update.found.is_none() && a.update.last_check > 0, "the next check is in a day, not in an hour");
        }
    }

    #[test]
    fn an_install_answer_counts_only_for_the_request_still_running() {
        let mut a = app();
        let ctx = egui::Context::default();
        a.on_update(false, Ok(found("0.9.0")));
        a.do_update_act(&ctx, Act::Install);
        assert!(matches!(a.update.install, Install::Idle), "the demo installs nothing");
        let job = Arc::new(AtomicBool::new(false));
        a.update.install = Install::Busy(job.clone());
        a.on_update_staged(Arc::default(), Err("stale".into()));
        assert!(matches!(a.update.install, Install::Busy(_)));
        a.do_update_act(&ctx, Act::Cancel);
        assert!(job.load(Ordering::Relaxed));
        a.on_update_staged(job.clone(), Err("cancelled".into()));
        assert!(matches!(a.update.install, Install::Idle), "a cancel is not a failure");
        a.update.install = Install::Busy(job.clone());
        a.on_update_staged(job, Err("no".into()));
        assert!(matches!(&a.update.install, Install::Failed(why) if why == "no"));
        a.on_update(false, Ok(found("0.9.1")));
        assert!(matches!(a.update.install, Install::Idle));
        // a newer release stops the download of the one before; the same one does not
        let job = Arc::new(AtomicBool::new(false));
        a.update.install = Install::Busy(job.clone());
        a.on_update(false, Ok(found("0.9.1")));
        assert!(!job.load(Ordering::Relaxed));
        a.on_update(false, Ok(found("0.9.2")));
        assert!(job.load(Ordering::Relaxed) && matches!(a.update.install, Install::Idle));
        // a withdrawn release stops its download
        let job = Arc::new(AtomicBool::new(false));
        a.update.install = Install::Busy(job.clone());
        a.on_update(false, Ok(nothing(false)));
        assert!(job.load(Ordering::Relaxed) && matches!(a.update.install, Install::Idle));
        // a failure reported at startup outlives the first check
        a.update.install = Install::Failed(update_install::FAILED_LINE.into());
        a.on_update(false, Ok(found("0.9.1")));
        assert!(matches!(a.update.install, Install::Failed(_)));
        a.on_update(false, Ok(found("0.9.1")));
        assert!(matches!(a.update.install, Install::Failed(_)), "an automatic check keeps the line");
        a.on_update(true, Ok(found("0.9.1")));
        assert!(matches!(a.update.install, Install::Idle), "a check by hand allows another try");
        // the opened .deb: its line stays until a newer version, or a check by hand
        let job: Arc<AtomicBool> = Arc::default();
        for (manual, version, stays) in [(false, "0.9.1", true), (false, "0.9.2", false), (true, "0.9.2", false)] {
            a.update.install = Install::Busy(job.clone());
            a.on_update_staged(job.clone(), Ok(Install::Opened { version: a.update.found.as_ref().unwrap().version.clone(), file: "m (1).deb".into() }));
            a.on_update(manual, Ok(found(version)));
            assert_eq!(matches!(a.update.install, Install::Opened { .. }), stays, "{manual} {version}");
        }
    }

    /// After a withdrawal the release before is the newest again, and its manifest is older than the one seen.
    #[test]
    fn a_withdrawn_release_is_neither_offered_nor_installed_any_more() {
        let older = || Err(update_core::OLDER.to_string());
        for manual in [false, true] {
            let mut a = app();
            a.on_update(false, Ok(found("0.9.0")));
            a.update.install = Install::Ready(Box::new(update_install::Staged::for_test("0.9.0")));
            a.on_update(manual, Err("the update server answered 503".into()));
            assert!(a.update.found.is_some() && matches!(a.update.install, Install::Ready(_)), "no answer says nothing about the release");
            a.on_update(manual, older());
            assert!(a.update.found.is_none() && matches!(a.update.install, Install::Idle));
            assert_eq!((a.update.seen.as_str(), a.update.line.contains("older")), (found("0.9.0").published_at.as_str(), manual));
            // a running download stops, and its answer is not taken
            a.on_update(false, Ok(found("0.9.0")));
            let job: Arc<AtomicBool> = Arc::default();
            a.update.install = Install::Busy(job.clone());
            a.on_update(manual, older());
            a.on_update_staged(job.clone(), Ok(Install::Ready(Box::new(update_install::Staged::for_test("0.9.0")))));
            assert!(job.load(Ordering::Relaxed) && matches!(a.update.install, Install::Idle));
        }
    }

    #[test]
    fn the_banner_draws_in_every_state() {
        let mut a = app();
        a.on_update(false, Ok(found("0.9.0")));
        let ctx = egui::Context::default();
        for install in [Install::Idle, Install::Busy(Arc::default()), Install::Opened { version: "0.9.0".into(), file: "m.deb".into() }, Install::Failed("x".repeat(160))] {
            a.update.install = install;
            ctx.run_ui(Default::default(), |ui| a.update_banner(ui)).textures_delta.clear();
        }
    }

    #[test]
    fn no_check_runs_in_demo_mode_or_with_the_placeholder_key() {
        let mut a = app();
        a.start_update_check();
        assert!(!a.update.checking && a.update.line.contains("Demo"));
        a.update.next_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(5));
        a.update_tick(&egui::Context::default());
        assert!(!a.update.checking);
    }

    #[test]
    fn the_update_events_pass_the_gate_signed_out() {
        let mut a = app();
        assert!(!a.logged_in);
        a.events.send(Evt::Update { manual: true, result: Ok(found("0.9.0")) });
        a.drain();
        assert!(a.update.found.is_some());
    }
}
