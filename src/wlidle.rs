// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The system's idle time on Wayland desktops that have the protocol `ext-idle-notify-v1` (KDE, Sway and others built on wlroots; GNOME has
//! its own service, see `src/away.rs`). The compositor is not asked for a time: it says when input stopped and when it is back. That comes over a
//! connection of its own, on a thread that sleeps in between, so nobody ever waits for an answer. Safe Rust over the crates that winit
//! already uses.
//! shortcut: the first seat only, as it was when the app started; a desktop with several seats, or one unplugged, is not followed.

use crate::away::FRESH;
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{Event, ExtIdleNotificationV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

/// What the compositor said last.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Input {
    /// Nothing yet, it has no such protocol, or the connection ended.
    Unknown,
    Active,
    /// There had been none for `FRESH` at this moment.
    StoppedBy(Instant),
}

impl Input {
    fn idle(self, now: Instant) -> Option<Duration> {
        match self {
            Input::Unknown => None,
            Input::Active => Some(Duration::ZERO),
            Input::StoppedBy(at) => Some(now.saturating_duration_since(at) + FRESH),
        }
    }
}

/// How long there has been no input in any program, None when the compositor does not say. The first call starts the thread that listens.
#[allow(clippy::disallowed_methods)] // the one place
pub fn idle() -> Option<Duration> {
    static INPUT: Mutex<Input> = Mutex::new(Input::Unknown);
    static START: Once = Once::new();
    if cfg!(test) {
        return None; // the user's desktop
    }
    START.call_once(|| {
        let listen = || Connection::connect_to_env().ok().map_or((), |c| watch(&c, &INPUT));
        let _ = std::thread::Builder::new().name("wayland-idle".into()).spawn(listen);
    });
    let input = *INPUT.lock().unwrap_or_else(|e| e.into_inner());
    input.idle(Instant::now())
}

struct Watch(&'static Mutex<Input>);

impl Watch {
    fn set(&self, input: Input) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = input;
    }
}

/// However listening ends, a panic included: what was said last must not hold for ever.
impl Drop for Watch {
    fn drop(&mut self) {
        self.set(Input::Unknown);
    }
}

/// Keeps `input` up to date until the connection ends; returns at once when the compositor lacks the protocol.
fn watch(conn: &Connection, input: &'static Mutex<Input>) {
    let _ = listen(conn, &mut Watch(input));
}

fn listen(conn: &Connection, state: &mut Watch) -> Result<(), Box<dyn std::error::Error>> {
    let (globals, mut queue) = registry_queue_init::<Watch>(conn)?;
    let qh = queue.handle();
    let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ())?;
    let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
    let ms = FRESH.as_millis() as u32;
    // version 1 has only the kind that also takes a playing video for someone at the computer
    let _notification = if notifier.version() >= 2 { notifier.get_input_idle_notification(ms, &seat, &qh, ()) } else { notifier.get_idle_notification(ms, &seat, &qh, ()) };
    queue.roundtrip(state)?;
    if *state.0.lock().unwrap_or_else(|e| e.into_inner()) == Input::Unknown {
        state.set(Input::Active); // it took the request, and tells only of changes
    }
    loop {
        queue.blocking_dispatch(state)?;
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Watch {
    fn event(state: &mut Self, _: &ExtIdleNotificationV1, event: Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            Event::Idled => state.set(Input::StoppedBy(Instant::now())),
            Event::Resumed => state.set(Input::Active),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Watch: ignore WlSeat);
delegate_noop!(Watch: ignore ExtIdleNotifierV1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    #[test]
    fn the_idle_time_goes_on_from_the_moment_the_compositor_said_so() {
        let t = Instant::now();
        assert_eq!(Input::Unknown.idle(t), None);
        assert_eq!(Input::Active.idle(t), Some(Duration::ZERO));
        assert_eq!(Input::StoppedBy(t).idle(t + Duration::from_secs(295)), Some(Duration::from_secs(300)));
        assert_eq!(Input::StoppedBy(t + Duration::from_secs(1)).idle(t), Some(FRESH), "never less than it said");
        assert_eq!(idle(), None, "a test run does not ask the desktop");
    }

    /// A request for a notification: its kind, the milliseconds and the notification's id.
    type Asked = (u32, u32, u32);

    /// The other end of the connection, as far as this file needs it: messages are the object, size and number in one word, and the arguments.
    struct Compositor(UnixStream);

    impl Compositor {
        fn send(&mut self, object: u32, number: u32, args: &[u8]) {
            let mut m = [object.to_ne_bytes(), ((8 + args.len() as u32) << 16 | number).to_ne_bytes()].concat();
            m.extend(args);
            self.0.write_all(&m).unwrap();
        }

        /// The next request: object, number, arguments. None when the app closed the connection.
        fn next(&mut self) -> Option<(u32, u32, Vec<u8>)> {
            let mut head = [0; 8];
            self.0.read_exact(&mut head).ok()?;
            let word = |i: usize| u32::from_ne_bytes(head[i..i + 4].try_into().unwrap());
            let mut args = vec![0; (word(4) >> 16) as usize - 8];
            self.0.read_exact(&mut args).ok()?;
            Some((word(0), word(4) & 0xffff, args))
        }

        fn done(&mut self, callback: u32) {
            self.send(callback, 0, &0u32.to_ne_bytes());
            self.send(1, 1, &callback.to_ne_bytes()); // the id is free again
        }

        /// Up to the request for a notification.
        fn greet(&mut self, globals: &[(&str, u32)]) -> Option<Asked> {
            let last = |args: &[u8]| u32::from_ne_bytes(args[args.len() - 4..].try_into().unwrap());
            let (mut registry, mut notifier) = (0, 0);
            loop {
                match self.next()? {
                    (1, 1, args) => {
                        registry = last(&args);
                        for (n, (name, version)) in globals.iter().enumerate() {
                            let mut text = name.as_bytes().to_vec();
                            text.push(0);
                            let len = text.len() as u32;
                            text.resize(text.len().next_multiple_of(4), 0);
                            self.send(registry, 0, &[&(n as u32).to_ne_bytes()[..], &len.to_ne_bytes(), &text, &version.to_ne_bytes()].concat());
                        }
                    }
                    (1, 0, args) => self.done(last(&args)),
                    (object, 0, args) if object == registry => {
                        if globals[u32::from_ne_bytes(args[..4].try_into().unwrap()) as usize].0 == "ext_idle_notifier_v1" {
                            notifier = last(&args);
                        }
                    }
                    (object, kind, args) if object == notifier => {
                        let word = |i: usize| u32::from_ne_bytes(args[i..i + 4].try_into().unwrap());
                        return Some((kind, word(4), word(0)));
                    }
                    other => panic!("unexpected request {other:?}"),
                }
            }
        }
    }

    /// Starts `watch` against a compositor that offers `globals`.
    fn start(globals: &[(&str, u32)]) -> (Compositor, Option<Asked>, &'static Mutex<Input>, std::thread::JoinHandle<()>) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let input: &'static Mutex<Input> = Box::leak(Box::new(Mutex::new(Input::Unknown)));
        let thread = std::thread::spawn(move || watch(&Connection::from_socket(theirs).expect("libwayland-client is installed"), input));
        let mut c = Compositor(ours);
        let asked = c.greet(globals);
        (c, asked, input, thread)
    }

    fn wait(input: &Mutex<Input>, what: &str, want: impl Fn(Input) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !want(*input.lock().unwrap()) {
            assert!(Instant::now() < end, "never {what}: {:?}", input.lock().unwrap());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_compositor_says_when_input_stops_and_is_back() {
        // version 2 is asked for input alone (request 2), version 1 for what it has (request 1)
        for (version, kind) in [(1, 1), (2, 2)] {
            let (mut c, asked, input, thread) = start(&[("wl_seat", 9), ("ext_idle_notifier_v1", version)]);
            let (asked_kind, ms, id) = asked.unwrap();
            assert_eq!((asked_kind, ms), (kind, 5000));
            let (_, _, sync) = c.next().unwrap();
            c.done(u32::from_ne_bytes(sync[..4].try_into().unwrap()));
            wait(input, "active", |i| i == Input::Active);
            c.send(id, 0, &[]);
            wait(input, "idle", |i| matches!(i, Input::StoppedBy(_)));
            c.send(id, 1, &[]);
            wait(input, "back", |i| i == Input::Active);
            drop(c);
            thread.join().unwrap();
            assert_eq!(*input.lock().unwrap(), Input::Unknown, "a lost connection is no answer");
        }
    }

    #[test]
    fn a_panic_while_listening_does_not_freeze_the_last_state() {
        let input: &'static Mutex<Input> = Box::leak(Box::new(Mutex::new(Input::Active)));
        let ended = std::thread::spawn(move || {
            let _watch = Watch(input);
            panic!("on purpose");
        });
        assert!(ended.join().is_err());
        assert_eq!(*input.lock().unwrap(), Input::Unknown);
    }

    #[test]
    fn a_compositor_without_the_protocol_or_a_seat_leaves_the_idle_time_unknown() {
        for globals in [&[("wl_seat", 9)][..], &[("ext_idle_notifier_v1", 1)], &[]] {
            let (_c, asked, input, thread) = start(globals);
            assert_eq!(asked, None);
            thread.join().unwrap();
            assert_eq!(*input.lock().unwrap(), Input::Unknown);
        }
    }
}
