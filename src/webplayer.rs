// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The native web view that plays a YouTube video inside the window (spec 039). It is a child view of the window, drawn by the system
//! web engine above everything egui paints, so it exists only while the player window is open and is moved to the player's rectangle
//! every frame; the moment the window is not drawn (closed, covered, signed out, another channel) the web view is destroyed.
//! macOS only (WKWebView through `wry`); elsewhere `SUPPORTED` is false and a card's click opens the browser.

use crate::youtube::{self, Video};

#[cfg(target_os = "macos")]
pub const SUPPORTED: bool = true;
#[cfg(not(target_os = "macos"))]
pub const SUPPORTED: bool = false;

/// What YouTube is told about the page that embeds the player (it refuses embeds that identify nobody). It names this program's public
/// source page, not the user, the server or the channel.
#[cfg(target_os = "macos")]
const REFERER: &str = "https://github.com/tjdownes/matterless";

#[derive(Default)]
pub struct WebPlayer {
    #[cfg(target_os = "macos")]
    view: Option<(String, wry::WebView)>,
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

    /// Called once per frame. `want` is the video and the player's rectangle (logical window coordinates) when the player window was
    /// drawn this frame, else None, which destroys the web view. Returns an error text when the web view could not be made; the
    /// caller then stops asking for it.
    pub fn sync(&mut self, frame: &eframe::Frame, want: Option<(&Video, [f64; 4])>) -> Result<(), String> {
        let Some((video, b)) = want else {
            self.close();
            return Ok(());
        };
        #[cfg(target_os = "macos")]
        {
            if self.view.as_ref().is_some_and(|(id, _)| *id != video.id) {
                self.view = None;
            }
            let rect = wry::Rect { position: wry::dpi::LogicalPosition::new(b[0], b[1]).into(), size: wry::dpi::LogicalSize::new(b[2], b[3]).into() };
            if let Some((_, v)) = &self.view {
                return v.set_bounds(rect).map_err(|e| e.to_string());
            }
            let view = build(frame, video, rect).map_err(|e| e.to_string())?;
            self.view = Some((video.id.clone(), view));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (frame, video, b);
            return Err("not supported on this system".into());
        }
        #[cfg(target_os = "macos")]
        Ok(())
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
