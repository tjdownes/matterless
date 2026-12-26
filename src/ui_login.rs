// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The sign-in page: the form, its single sign-on part, and what the server and the sign-in window or browser answer (the rules are in `sso`).

use super::*;

/// The sign-in form: what is typed in it, and an attempt on its way.
#[derive(Default)]
pub struct Form {
    pub url: String,
    pub user: String,
    pub pass: String,
    pub mfa: String,
    pub pat: String,
    pub stay: bool,
    /// The login screen shows the personal-access-token form; `token_login` is how the current/last session signed in.
    pub use_token: bool,
    /// A login or resume is in flight; the button is disabled so it cannot be sent twice.
    pub busy: bool,
    /// A browser sign-in in progress (`sso`); any other sign-in attempt ends it (`next_gen`).
    pub sso: Option<sso::Step>,
}

impl App {
    pub(crate) fn login_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            // the form is taller than the smallest window once the sign-in services are listed
            let height = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((height - 540.0).max(0.0) / 2.0);
                    ui.allocate_ui(vec2(380.0, 540.0), |ui| {
                        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            ui.horizontal(|ui| {
                                if let Some(t) = &self.logo {
                                    ui.add(egui::Image::new((t.id(), vec2(48.0, 48.0))));
                                }
                                ui.label(RichText::new("matterless").size(26.0).strong());
                            });
                            ui.add_space(4.0);
                            let intro = if self.login.use_token {
                                "Sign in with a personal access token: create one in Mattermost under Profile > Security > Personal Access Tokens (your administrator must allow them). If your account signs in with Google, GitLab or SAML, you can also use the browser button below."
                            } else {
                                "Sign in to your Mattermost server. Your password is only sent to the server you enter."
                            };
                            ui.label(RichText::new(intro).color(pal().muted));
                            ui.add_space(18.0);
                            field(ui, "Server", &mut self.login.url, false);
                            let enter_field = if self.login.use_token {
                                field(ui, "Personal access token", &mut self.login.pat, true)
                            } else {
                                field(ui, "Username or email", &mut self.login.user, false);
                                let pw = field(ui, "Password", &mut self.login.pass, true);
                                let mf = field(ui, "MFA code (if enabled)", &mut self.login.mfa, false);
                                if pw.lost_focus() { pw } else { mf }
                            };
                            match store::storage() {
                                store::Storage::Keychain => drop(crate::kit::outlined(ui, |ui| ui.checkbox(&mut self.login.stay, "Stay signed in on this computer"))),
                                store::Storage::File => drop(crate::kit::outlined(ui, |ui| ui.checkbox(&mut self.login.stay, "Stay signed in (development mode: kept in a file)"))),
                                store::Storage::Off => {
                                    let mut unavailable = false; // a disabled box must not look ticked
                                    ui.add_enabled(false, egui::Checkbox::new(&mut unavailable, "Stay signed in (unavailable: keychain off)"));
                                }
                            }
                            ui.add_space(8.0);
                            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let btn = egui::Button::new(RichText::new(if self.login.busy { "Logging in…" } else { "Log in" }).color(pal().on_accent).strong()).fill(pal().accent).min_size(vec2(ui.available_width(), 44.0));
                            let pressed_enter = enter && enter_field.lost_focus() && !self.about;
                            let clicked = ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| ui.add(btn).clicked()).inner; // (not disabled while busy: egui would fade the label to a low contrast; clicks are ignored below) (centred: the column's left alignment put the label at the left edge)
                            if (clicked || pressed_enter) && !self.login.busy {
                                self.login.busy = true;
                                self.status = "logging in…".into();
                                self.token_login = self.login.use_token;
                                if self.login.use_token {
                                    let token = std::mem::take(&mut self.login.pat);
                                    let attempt = self.next_gen();
                                    self.cmd(Cmd::LoginToken { url: self.login.url.clone(), token, attempt });
                                } else {
                                    let (pass, mfa) = (std::mem::take(&mut self.login.pass), std::mem::take(&mut self.login.mfa));
                                    let attempt = self.next_gen();
                                    self.cmd(Cmd::Login { url: self.login.url.clone(), user: self.login.user.clone(), pass, mfa, attempt });
                                }
                            }
                            ui.add_space(4.0);
                            let switch = if self.login.use_token { "Use username and password instead" } else { "Use a personal access token instead" };
                            if ui.link(switch).clicked() {
                                self.login.use_token = !self.login.use_token; // which form is shown # secret-ok
                                self.status.clear();
                            }
                            self.sso_ui(ui);
                            ui.add_space(8.0);
                            let col = if self.status.ends_with('…') { pal().muted } else { pal().error };
                            ui.label(RichText::new(&self.status).color(col));
                            ui.add_space(8.0);
                            self.server_links(ui);
                            if ui.link("About matterless").clicked() {
                                self.about = true;
                            }
                        });
                    });
                });
                a11y::reveal(ui);
            });
        });
        self.about_ui(ui);
    }

    /// The single sign-on part of the login form.
    fn sso_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let (mut ask, mut chosen, mut cancel) = (false, None, false);
        match &self.login.sso {
            // a password or token sign-in is on its way: this would silently cancel it
            None if self.login.busy => {}
            None => ask = ui.link(if sso::IN_APP { "Single sign-on" } else { "Sign in with your browser (single sign-on)" }).clicked(),
            // the address was edited after asking: what is listed belongs to the old one
            Some(sso::Step::Asking(u) | sso::Step::Choose(u, _)) if api::normalize(&self.login.url).ok().as_deref() != Some(u) => cancel = true,
            Some(sso::Step::Asking(_)) => {
                ui.label(RichText::new("Asking the server…").color(pal().muted));
                cancel = ui.link("Cancel").clicked();
            }
            Some(sso::Step::Choose(server, list)) => {
                for p in list {
                    if ui.button(format!("Continue with {}", p.label)).clicked() {
                        chosen = Some((server.clone(), p.clone()));
                    }
                }
                cancel = ui.link("Cancel").clicked();
            }
            Some(sso::Step::Waiting(_)) => {
                let how = if sso::IN_APP { "Sign in in the window that opened." } else { "Sign in in your browser. When it asks, let it open matterless." };
                ui.label(RichText::new(how).color(pal().muted));
                cancel = ui.link("Cancel").clicked();
            }
        }
        if cancel {
            self.next_gen();
        }
        if ask && sso::IN_APP && signin_window::helper().is_none() {
            self.status = sso::UNAVAILABLE.into();
        } else if ask {
            match api::normalize(&self.login.url) {
                Ok(url) => {
                    let attempt = self.next_gen();
                    (self.login.busy, self.status) = (false, String::new());
                    self.login.sso = Some(sso::Step::Asking(url.clone()));
                    self.cmd(Cmd::SsoOptions { url, attempt });
                }
                Err(e) => self.status = e.to_string(),
            }
        }
        if let Some((server, p)) = chosen {
            match sso::Attempt::new(&server, std::time::Instant::now()) {
                Ok(mut a) => {
                    self.status.clear();
                    if !sso::IN_APP {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(a.page(&p)));
                    } else {
                        // never the system browser instead: its answer would pass through a command line
                        let ctx = ui.ctx().clone();
                        let opened = signin_window::helper().and_then(|h| signin_window::open(std::process::Command::new(h), &a.page(&p), move || ctx.request_repaint()).ok());
                        let Some(w) = opened else {
                            self.status = sso::UNAVAILABLE.into();
                            self.login.sso = None;
                            return;
                        };
                        a.window = Some(w);
                    }
                    self.login.sso = Some(sso::Step::Waiting(a));
                }
                Err(e) => self.status = e,
            }
        }
    }

    /// What our sign-in window (Linux) has to say.
    pub(crate) fn poll_sso_window(&mut self, ctx: &egui::Context) {
        let Some(sso::Step::Waiting(a)) = &mut self.login.sso else { return };
        let Some(answer) = a.window.as_mut().and_then(signin_window::Window::poll) else { return };
        match answer {
            signin_window::Answer::Link(link) => {
                self.focus_for_link(ctx, std::time::Instant::now());
                self.on_sso_answer(&link);
                if matches!(self.login.sso, Some(sso::Step::Waiting(_))) {
                    self.login.sso = None; // the window is gone: nothing else can arrive
                    self.status = "The sign-in answer does not belong to this server and attempt. Check that the server address is the one the server itself uses.".into();
                }
            }
            signin_window::Answer::Closed => (self.login.sso, self.status) = (None, "The sign-in window was closed. If you had finished signing in there, check that the server address is the one the server itself uses.".into()),
            signin_window::Answer::Failed => (self.login.sso, self.status) = (None, sso::UNAVAILABLE.into()),
        }
    }

    pub(crate) fn on_sso_options(&mut self, r: Result<(String, Vec<sso::Provider>), String>) {
        if !matches!(self.login.sso, Some(sso::Step::Asking(_))) {
            return;
        }
        self.login.sso = None;
        match r {
            Ok((_, list)) if list.is_empty() => self.status = "This server offers no browser sign-in. Use a password or a personal access token.".into(),
            Ok((server, list)) => {
                self.status.clear();
                self.login.sso = Some(sso::Step::Choose(server, list));
            }
            Err(e) => self.status = e,
        }
    }

    /// A `…/login/desktop` link from outside. Only the answer to the attempt that is waiting signs in; nothing of the link is shown or logged.
    pub(crate) fn on_sso_answer(&mut self, link: &str) {
        let Some(sso::Step::Waiting(a)) = &self.login.sso else {
            if !self.logged_in {
                self.status = "A sign-in link arrived that no sign-in here is waiting for. Start again below.".into();
            }
            return;
        };
        let Some(code) = a.accept(link, std::time::Instant::now()) else {
            self.status = "Ignored a sign-in link that does not belong to this attempt.".into();
            return; // the real answer may still come
        };
        let url = a.server.clone();
        self.login.url = url.clone();
        self.login.busy = true;
        self.status = "signing in…".into();
        (self.login.use_token, self.token_login) = (false, false);
        let attempt = self.next_gen(); // also ends this attempt: the code is used once
        self.cmd(Cmd::LoginSso { url, code, attempt });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_link_counts_only_for_the_waiting_attempt_and_once() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.logged_in = false;
        let ctx = egui::Context::default();
        extlink::offer(&app.ext.inbox, "mattermost://chat.example.com/login/desktop?x".into());
        app.open_external_links(&ctx);
        assert!(app.ext.focus.is_none(), "nothing is waiting: the window is not raised");
        let link = |state: &str| format!("mattermost://chat.example.com/login/desktop?client_token={state}&server_token=abc");
        app.on_sso_answer(&link("x"));
        assert!(!app.login.busy && app.login.sso.is_none());
        let a = sso::Attempt::new("https://chat.example.com", std::time::Instant::now()).unwrap();
        let page = a.page(&sso::Provider { label: String::new(), path: "/oauth/google/login" });
        let state = page.split_once('=').unwrap().1.to_string();
        app.login.sso = Some(sso::Step::Waiting(a));
        app.on_sso_answer(&link("x"));
        assert!(!app.login.busy && app.login.sso.is_some(), "a stranger's link must not end the attempt");
        app.on_sso_answer(&link(&state));
        assert!(app.login.busy && app.login.sso.is_none());
        assert!(!app.status.contains("abc"));
    }

    /// A sign-in window that runs `script` (it reads the page from stdin) has answered; what the app made of it.
    #[cfg(unix)]
    fn window_says(script: &str) -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.logged_in = false;
        let mut a = sso::Attempt::new("https://chat.example.com", std::time::Instant::now()).unwrap();
        let page = a.page(&sso::Provider { label: String::new(), path: "/oauth/google/login" });
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", script]);
        let (tx, woken) = std::sync::mpsc::channel();
        a.window = Some(signin_window::open(c, &page, move || { let _ = tx.send(()); }).unwrap());
        app.login.sso = Some(sso::Step::Waiting(a));
        woken.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        app.poll_sso_window(&egui::Context::default());
        app
    }

    #[cfg(unix)]
    #[test]
    fn every_outcome_of_the_sign_in_window_ends_the_attempt() {
        for (script, status) in [
            ("read page; exit 0", "The sign-in window was closed."),
            ("exit 127", sso::UNAVAILABLE),
            ("read page; echo 'mattermost://chat.example.com/login/desktop?client_token=x&server_token=abc'", "The sign-in answer does not belong to this server and attempt."), // # secret-ok
            ("read page; echo \"mattermost://evil.example/login/desktop?client_token=${page##*=}&server_token=abc\"", "The sign-in answer does not belong to this server and attempt."), // # secret-ok
        ] {
            let app = window_says(script);
            assert!(app.login.sso.is_none() && !app.login.busy, "{script}");
            assert!(app.status.starts_with(status), "{script}: {}", app.status);
        }
        let app = window_says("read page; echo \"mattermost://chat.example.com/login/desktop?client_token=${page##*=}&server_token=abc\""); // # secret-ok
        assert!(app.login.sso.is_none() && app.login.busy, "the right answer signs in");
        assert_eq!((app.login.url.as_str(), app.status.as_str()), ("https://chat.example.com", "signing in…"));
    }
}
