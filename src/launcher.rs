// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Linux launcher count: the `com.canonical.Unity.LauncherEntry` `Update` signal, which KDE's task manager, the Ubuntu dock, Dash to
//! Dock and others show on the app's launcher icon. Safe Rust over zbus (already in the tree through eframe: accesskit_unix).
//! The launcher matches the signal's uri to `matterless.desktop` (see `packaging/linux`).

use std::collections::HashMap;
use std::sync::OnceLock;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// The session bus connection, made on first use. `None` (no session bus: a server, a container) is remembered, so there is no error and no
/// retry. shortcut: a bus that appears later is not noticed until the app restarts.
static BUS: OnceLock<Option<Connection>> = OnceLock::new();

/// The session bus, never the user's in a test run (also asked by `tray` whether something shows tray icons).
pub fn bus() -> Option<&'static Connection> {
    BUS.get_or_init(|| if cfg!(test) { None } else { Connection::session().ok() }).as_ref()
}

/// Send the count to the launcher; `(0, false)` clears it. Quick (one socket write after the first call), made only when the label changes.
pub fn set_count((count, visible): (i64, bool)) {
    let Some(bus) = bus() else { return };
    let props = HashMap::from([("count", Value::from(count)), ("count-visible", Value::from(visible))]);
    let _ = bus.emit_signal(None::<&str>, "/com/canonical/unity/launcherentry/1", "com.canonical.Unity.LauncherEntry", "Update", &("application://matterless.desktop", props));
}
