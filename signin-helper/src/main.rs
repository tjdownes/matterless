// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! `matterless-signin`: the single sign-on window on Linux (`src/signin_window.rs` starts it). It reads the start page's address from its
//! stdin (nothing secret in argv or the environment), shows it in a WebKitGTK view that keeps nothing on disk, writes the server's answer
//! as one line to stdout and exits. It exits too when its stdin closes (the app cancelled or ended).

#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = window::run() {
        eprintln!("matterless-signin: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("matterless-signin is for Linux only; elsewhere matterless uses the system browser");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
mod window {
    use gtk::prelude::*;
    use signin_helper::{Nav, nav, title};
    use std::{error::Error, io::{Read, Write}};
    use url::Url;
    use webkit2gtk::WebViewExt;
    use wry::{NewWindowResponse, PageLoadEvent, PermissionResponse, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

    pub fn run() -> Result<(), Box<dyn Error>> {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let start = Url::parse(line.trim())?;
        std::thread::spawn(|| {
            let mut rest = [0u8; 64];
            while matches!(std::io::stdin().read(&mut rest), Ok(1..)) {}
            std::process::exit(0);
        });
        gtk::init()?;
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_default_size(560, 720);
        window.set_title(&title(start.as_str()));
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        window.add(&body);
        let (own, shown) = (start.clone(), window.clone());
        let view = WebViewBuilder::new()
            .with_incognito(true) // an ephemeral WebKit context: no cookies, cache or storage on disk
            .with_url(start.as_str())
            .with_navigation_handler(move |address| match nav(&address, &own) {
                Nav::Load => true,
                Nav::Refuse => false,
                Nav::Answer(link) => {
                    let mut out = std::io::stdout();
                    let sent = writeln!(out, "{link}").and_then(|()| out.flush());
                    std::process::exit(i32::from(sent.is_err()));
                }
            })
            // committed main-frame pages only: a frame cannot rename the window
            // (not on `Finished`, which also follows a load that failed and never showed that address)
            .with_on_page_load_handler(move |event, address| {
                if matches!(event, PageLoadEvent::Started) {
                    shown.set_title(&title(&address));
                }
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| PermissionResponse::Deny)
            .build_gtk(&body)?;
        // a full-screen page would hide the title that names the site: `true` means handled, so nothing happens
        view.webview().connect_enter_fullscreen(|_| true);
        window.connect_delete_event(|_, _| {
            gtk::main_quit();
            gtk::glib::Propagation::Proceed
        });
        window.show_all();
        gtk::main();
        Ok(())
    }
}
