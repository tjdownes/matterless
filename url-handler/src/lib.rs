// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Receives the macOS "open this URL" Apple event (`kAEGetURL`) that winit does not expose, and hands each URL string to a callback;
//! lets the app veto a quit (`hold_quit`), which winit does not expose either; and reads whether the user lets this app show notifications.
//! This is one of six crates of the project with `unsafe` (the others: `taskbar-badge`, `spell-win` and the helper programs
//! `latex-helper`, `pdf-helper` and `video-helper`); off macOS `install` does nothing.

/// Register `on_url` for every URL the system hands to this process. Call once, on the main thread, before the event loop starts (a
/// launch by link delivers its event right after start-up). It creates the shared NSApplication first (as winit would), so that
/// AppKit's own handler is in place and ours replaces it. `on_url` runs on the main thread: it must be quick and must not block.
/// No-op off macOS, when not on the main thread, and on a second call.
pub fn install(on_url: impl Fn(String) + Send + Sync + 'static) {
    imp::install(Box::new(on_url));
}

/// Ask `hold` before the app is quit from its menu, Cmd+Q or the Dock (winit cannot veto those): true cancels the quit. A logout,
/// restart or shutdown is never asked about. Call once, after the event loop's app delegate exists. No-op off macOS.
pub fn hold_quit(hold: impl Fn() -> bool + Send + Sync + 'static) {
    imp::hold_quit(Box::new(hold));
}

/// Call `reopen` when the Dock icon is clicked while no window is on screen (winit does not expose this either). Call once, after the
/// event loop's app delegate exists. No-op off macOS.
pub fn on_reopen(reopen: impl Fn() + Send + Sync + 'static) {
    imp::on_reopen(Box::new(reopen));
}

/// Asks macOS for this app's notification permission and gives `answer` the number (`UNAuthorizationStatus`: 0 never asked, 1 denied,
/// 2 allowed, ...), on a thread of the system's. Nobody waits, the user is not asked, nothing is changed. No answer outside an app bundle
/// (`cargo run`), when macOS refuses, and off macOS. The first call can take a moment: not on the UI thread.
pub fn notification_status(answer: impl Fn(isize) + Send + 'static) {
    imp::notification_status(answer);
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, Imp, NSObject, Sel};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use std::sync::OnceLock;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}

    pub fn notification_status(answer: impl Fn(isize) + Send + 'static) {
        let done = block2::RcBlock::new(move |settings: *mut AnyObject| {
            // SAFETY: the UNNotificationSettings that macOS passes, valid during the call; a plain getter that returns an NSInteger enum.
            if let Some(settings) = unsafe { settings.as_ref() } {
                answer(unsafe { msg_send![settings, authorizationStatus] });
            }
        });
        // SAFETY: plain getters, and a method that copies the block it gets and may be called on any thread; the block is Send. Outside an app
        // bundle the notification center raises an exception: the path is looked at, not the bundle's identifier, which the
        // notification library replaces with another app's. What it raises all the same is caught, and is no answer.
        let _ = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
            let bundle: Retained<AnyObject> = msg_send![objc2::class!(NSBundle), mainBundle];
            let path: Option<Retained<objc2_foundation::NSString>> = msg_send![&*bundle, bundlePath];
            if path.is_some_and(|p| p.to_string().ends_with(".app")) {
                let center: Retained<AnyObject> = msg_send![objc2::class!(UNUserNotificationCenter), currentNotificationCenter];
                let _: () = msg_send![&*center, getNotificationSettingsWithCompletionHandler: &*done];
            }
        }));
    }

    static CALLBACK: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();
    static HOLD: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();
    static REOPEN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    /// 'why?': the quit reason, present on the quit event of a logout, restart or shutdown.
    const QUIT_REASON: u32 = u32::from_be_bytes(*b"why?");

    /// `applicationShouldTerminate:`, returning NSTerminateCancel (0) or NSTerminateNow (1).
    extern "C-unwind" fn should_terminate(_this: &AnyObject, _cmd: Sel, app: &AnyObject) -> usize {
        // SAFETY: plain getters; with no current event the first returns nil, and messaging nil through `Option` stops here.
        let system = unsafe {
            let mgr: Retained<AnyObject> = msg_send![objc2::class!(NSAppleEventManager), sharedAppleEventManager];
            let event: Option<Retained<AnyObject>> = msg_send![&*mgr, currentAppleEvent];
            let why: Option<Retained<AnyObject>> = event.and_then(|e| msg_send![&*e, attributeDescriptorForKeyword: QUIT_REASON]);
            why.is_some()
        };
        let held = !system && HOLD.get().is_some_and(|hold| hold());
        if held {
            // hidden with Cmd+H (the Dock can still quit it): the question must be seen
            // SAFETY: `unhide:` takes an optional sender; `app` is the NSApplication AppKit passed.
            let _: () = unsafe { msg_send![app, unhide: None::<&AnyObject>] };
        }
        usize::from(!held)
    }

    pub fn hold_quit(hold: Box<dyn Fn() -> bool + Send + Sync>) {
        if MainThreadMarker::new().is_none() || HOLD.set(hold).is_err() {
            return;
        }
        // SAFETY: the signature AppKit calls (NSUInteger, self, _cmd, NSApplication), which "Q@:@" describes.
        unsafe {
            let imp: Imp = std::mem::transmute(should_terminate as extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize);
            add_to_delegate(sel!(applicationShouldTerminate:), imp, c"Q@:@");
        }
    }

    /// `applicationShouldHandleReopen:hasVisibleWindows:`; yes lets AppKit do its usual part too.
    extern "C-unwind" fn should_reopen(_this: &AnyObject, _cmd: Sel, _app: &AnyObject, visible: Bool) -> Bool {
        if !visible.as_bool() && let Some(reopen) = REOPEN.get() {
            reopen();
        }
        Bool::YES
    }

    pub fn on_reopen(reopen: Box<dyn Fn() + Send + Sync>) {
        if MainThreadMarker::new().is_none() || REOPEN.set(reopen).is_err() {
            return;
        }
        // SAFETY: the signature AppKit calls (BOOL, self, _cmd, NSApplication, BOOL).
        unsafe {
            let imp: Imp = std::mem::transmute(should_reopen as extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, Bool) -> Bool);
            add_to_delegate(sel!(applicationShouldHandleReopen:hasVisibleWindows:), imp, c"B@:@B");
        }
    }

    /// Give the app delegate a method it does not have (a class that already has it keeps its own).
    ///
    /// SAFETY: call on the main thread; `imp` must have the signature AppKit uses for `sel`, described by `types`.
    unsafe fn add_to_delegate(sel: Sel, imp: Imp, types: &std::ffi::CStr) {
        let Some(app) = shared_application() else { return };
        // SAFETY: the delegate is an object for as long as the event loop runs; the method is the caller's promise.
        unsafe {
            let delegate: Option<Retained<AnyObject>> = msg_send![&*app, delegate];
            let Some(delegate) = delegate else { return };
            objc2::ffi::class_addMethod(std::ptr::from_ref(delegate.class()).cast_mut(), sel, imp, types.as_ptr());
        }
    }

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
            fn handle_get_url(&self, event: Option<&AnyObject>, _reply: Option<&AnyObject>) { // (nothing promises that neither is nil)
                let Some(event) = event else { return };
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
    pub fn hold_quit(_hold: Box<dyn Fn() -> bool + Send + Sync>) {}
    pub fn on_reopen(_reopen: Box<dyn Fn() + Send + Sync>) {}
    pub fn notification_status(_answer: impl Fn(isize) + Send + 'static) {}
}

#[cfg(test)]
mod tests {
    /// A test program is no app bundle, where macOS would raise an exception that ends the process.
    #[test]
    #[allow(clippy::disallowed_methods)] // a test program gets no answer: that is what is tested
    fn outside_an_app_nobody_is_asked_about_notifications() {
        let (tx, rx) = std::sync::mpsc::channel();
        super::notification_status(move |status| tx.send(status).unwrap());
        assert_eq!(rx.recv(), Err(std::sync::mpsc::RecvError), "the answer's closure is dropped unused");
    }
}
