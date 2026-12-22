// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Receives the macOS "open this URL" Apple event (`kAEGetURL`) that winit does not expose, and hands each URL string to a callback.
//! This is one of two crates of the project with `unsafe` (the other is `taskbar-badge`); off macOS `install` does nothing.

/// Register `on_url` for every URL the system hands to this process. Call once, on the main thread, before the event loop starts (a
/// launch by link delivers its event right after start-up). It creates the shared NSApplication first (as winit would), so that
/// AppKit's own handler is in place and ours replaces it. `on_url` runs on the main thread: it must be quick and must not block.
/// No-op off macOS, when not on the main thread, and on a second call.
pub fn install(on_url: impl Fn(String) + Send + Sync + 'static) {
    imp::install(Box::new(on_url));
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use std::sync::OnceLock;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    static CALLBACK: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();

    // 'GURL' (the event class and id of "get URL") and '----' (the direct-object parameter that holds the URL), as four-character codes.
    const GURL: u32 = u32::from_be_bytes(*b"GURL");
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "MatterlessUrlHandler"]
        struct Handler;

        impl Handler {
            #[unsafe(method(handleGetURL:withReplyEvent:))]
            fn handle_get_url(&self, event: &AnyObject, _reply: &AnyObject) {
                // SAFETY: `event` is the NSAppleEventDescriptor the manager passes; both calls are plain getters that return nil or an object.
                let url = unsafe {
                    let param: Option<Retained<AnyObject>> = msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT];
                    let s: Option<Retained<objc2_foundation::NSString>> = param.and_then(|p| msg_send![&*p, stringValue]);
                    s.map(|s| s.to_string())
                };
                if let (Some(url), Some(cb)) = (url, CALLBACK.get()) {
                    cb(url);
                }
            }
        }
    );

    /// `[NSApplication sharedApplication]` through the runtime, to avoid another crate for one call.
    fn shared_application() -> Option<Retained<AnyObject>> {
        // SAFETY: a plain class method with no arguments; called on the main thread (checked by the caller).
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] }
    }

    pub fn install(cb: Box<dyn Fn(String) + Send + Sync>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        if CALLBACK.set(cb).is_err() {
            return;
        }
        // AppKit installs its own kAEGetURL handler when the application object is created: ours must come after it.
        let _ = shared_application();
        let handler: Retained<Handler> = unsafe { msg_send![Handler::alloc(mtm), init] };
        // SAFETY: the selector exists on `Handler` with the (event, reply) signature the manager calls. The manager does not retain its
        // handler, so it is leaked on purpose: it must live as long as the process.
        unsafe {
            let mgr: Retained<AnyObject> = msg_send![objc2::class!(NSAppleEventManager), sharedAppleEventManager];
            let _: () = msg_send![&*mgr, setEventHandler: &*handler, andSelector: sel!(handleGetURL:withReplyEvent:), forEventClass: GURL, andEventID: GURL];
        }
        std::mem::forget(handler);
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn install(_cb: Box<dyn Fn(String) + Send + Sync>) {}
}
