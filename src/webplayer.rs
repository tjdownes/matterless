// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The native web view that plays a YouTube video inside the window (specs 039 and 042). It is a child view of the window, drawn by the
//! system web engine above everything egui paints. For the player window it exists only while the window is drawn; for the in-place
//! player it is moved over the card every frame, hidden (not destroyed: the sound goes on) whenever the card cannot be covered, and
//! destroyed when the video stops, the channel or team changes, or the user signs out. One web view at a time.
//! macOS only (WKWebView through `wry`); elsewhere `SUPPORTED` is false and a card's click opens the browser.

#[cfg(target_os = "macos")]
use crate::youtube;
use crate::youtube::Video;

#[cfg(target_os = "macos")]
pub const SUPPORTED: bool = true;
#[cfg(not(target_os = "macos"))]
pub const SUPPORTED: bool = false;

/// What YouTube is told about the page that embeds the player (it refuses embeds that identify nobody). It names this program's public
/// source page, not the user, the server or the channel.
#[cfg(target_os = "macos")]
const REFERER: &str = "https://github.com/tjdownes/matterless";

/// What the app wants of the web view this frame.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // the web view exists on macOS only
pub enum Place<'a> {
    /// No web view: destroy it.
    Gone,
    /// This video, visible, at these bounds (logical window coordinates). Made if it does not exist yet.
    Show(&'a Video, [f64; 4]),
    /// This video's view stays alive (the sound goes on) but is not drawn. Nothing is made.
    Hide(&'a Video),
}

#[derive(Default)]
pub struct WebPlayer {
    #[cfg(target_os = "macos")]
    view: Option<(String, wry::WebView)>,
    /// The view is visible (not hidden by `Place::Hide`).
    #[cfg(target_os = "macos")]
    shown: bool,
}

impl WebPlayer {
    /// Destroy the web view (stops the video and the sound).
    pub fn close(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if let Some((_, v)) = self.view.take() {
                let _ = v.focus_parent(); // the window gets the keyboard back if the video had it
                let _ = v.load_url("about:blank"); // stops the sound even if the native view lingers a moment
            }
        }
    }

    /// The window gets the keyboard back (the user clicked something of ours while the video had it).
    pub fn give_back_keyboard(&self) {
        #[cfg(target_os = "macos")]
        if let Some((_, v)) = &self.view {
            let _ = v.focus_parent();
        }
    }

    /// Ask the page how far the video has played. The answer (whole seconds, `youtube::parse_time`) arrives on the channel; if there
    /// is no page, or it is destroyed first, the channel is closed. The page can only answer this question: it cannot call the program.
    pub fn ask_time(&self) -> std::sync::mpsc::Receiver<Option<u32>> {
        let (tx, rx) = std::sync::mpsc::channel::<Option<u32>>();
        #[cfg(not(target_os = "macos"))]
        drop(tx);
        #[cfg(target_os = "macos")]
        if let Some((_, v)) = &self.view {
            let _ = v.evaluate_script_with_callback("(document.querySelector('video') || {}).currentTime", move |r| {
                let _ = tx.send(youtube::parse_time(&r));
            });
        }
        rx
    }

    /// Called once per frame. Returns an error text when the web view could not be made; the caller then stops asking for it.
    pub fn sync(&mut self, frame: &eframe::Frame, want: Place) -> Result<(), String> {
        let video = match want {
            Place::Gone => {
                self.close();
                return Ok(());
            }
            Place::Hide(video) | Place::Show(video, _) => video,
        };
        #[cfg(target_os = "macos")]
        {
            if self.view.as_ref().is_some_and(|(id, _)| *id != video.id) {
                self.close();
            }
            let Place::Show(_, b) = want else {
                if self.shown
                    && let Some((_, v)) = &self.view
                {
                    let _ = v.focus_parent(); // a hidden view must not keep the keyboard (the composer would stop typing)
                    let _ = v.set_visible(false);
                }
                self.shown = false;
                return Ok(());
            };
            let rect = wry::Rect { position: wry::dpi::LogicalPosition::new(b[0], b[1]).into(), size: wry::dpi::LogicalSize::new(b[2], b[3]).into() };
            if let Some((_, v)) = &self.view {
                v.set_bounds(rect).map_err(|e| e.to_string())?;
                if !self.shown {
                    v.set_visible(true).map_err(|e| e.to_string())?;
                    self.shown = true;
                }
                return Ok(());
            }
            let view = build(frame, video, rect).map_err(|e| e.to_string())?;
            self.view = Some((video.id.clone(), view));
            self.shown = true;
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (frame, video);
            Err("not supported on this system".into())
        }
    }
}

#[cfg(target_os = "macos")]
fn build(frame: &eframe::Frame, video: &Video, bounds: wry::Rect) -> wry::Result<wry::WebView> {
    use wry::{NewWindowResponse, PermissionResponse, WebViewBuilder, http::{HeaderMap, HeaderValue, header::REFERER as REFERER_HEADER}};
    let mut headers = HeaderMap::new();
    headers.insert(REFERER_HEADER, HeaderValue::from_static(REFERER));
    WebViewBuilder::new()
        .with_bounds(bounds)
        .with_incognito(true) // nothing is kept: no cookies, no storage, no cache on disk
        .with_devtools(false)
        .with_focused(false) // the window keeps the keyboard (Esc closes) until the user clicks into the video
        .with_general_autofill_enabled(false)
        .with_url_and_headers(youtube::embed_url(video), headers)
        .with_navigation_handler(|url| youtube::nav_allowed(&url)) // every frame's navigation, not only the top one
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny) // no pop-ups
        // no download handler on purpose: without one wry cancels every download at once (a handler that says no would only refuse at the end)
        .with_background_color((0, 0, 0, 255))
        .with_permission_handler(|_| PermissionResponse::Deny) // no camera, microphone or the like
        // not set, on purpose: ipc handler (no page-to-app channel), custom protocols, initialization scripts, user agent
        .build_as_child(frame)
}
