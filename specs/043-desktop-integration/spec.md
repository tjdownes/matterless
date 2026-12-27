# Feature Specification: Desktop integration (Dock badge, notification click, mattermost:// links, connection notice)

**Feature Branch**: `feat/desktop-integration` (beads mtl-grx, mtl-aer, mtl-nrh, mtl-rkv)
**Status**: Implemented; not verified on a real Dock, notification or hidden window (built without a screen).

## User Scenarios & Testing

1. A mention arrives while the app is in the background: the Dock icon shows its count; with only unread (no mention) messages it shows a dot; after reading or signing out it is clear.
2. A notification appears for a message in another channel; clicking it opens that channel and brings the window forward (Windows: while the banner is on the screen; Linux: where the notification server supports actions; mtl-gty).
3. A message contains `mattermost://my-server/team/channels/name` or `.../pl/<id>`: clicking opens it in the app. For another host nothing opens and the status line names the host.
4. The server goes away: nothing shows for the first two failed attempts; from the third in a row the banner "Connection lost, retrying…" shows until the link is back.
5. The window is minimised or covered: messages, counts, notifications and the badge keep updating.

## Requirements

- **FR-001** (`src/desktop.rs`): `badge_label(mentions, unread_channels)` gives `""`, `"•"`, `"N"` or `"99+"`; `set_badge` uses `NSApplication.dockTile().setBadgeLabel` through objc2 (safe API, main thread only, no-op elsewhere). Dependencies `objc2`, `objc2-app-kit`, `objc2-foundation` (MIT or Apache-2.0; already in `Cargo.lock` through winit). The app crate has no `unsafe`.
- **FR-002**: `notify::show` takes a click callback. On macOS notify-rust only reports a click through `NotificationHandle::wait_for_action`, which blocks until the user acts; each such wait runs on its own thread, at most 8 at once (beyond that the notification is sent without click handling). The callback sends `Evt::OpenChannel(channel id)`; the app opens the channel if it is in the loaded team and asks for focus (`Minimized(false)`, `Focus`). Elsewhere the callback is unused (Linux would need an action button; Windows toasts have no callback in this library).
- **FR-003** (`src/permalink.rs`): `parse` also accepts `mattermost://host/…`, read with the server's own scheme so host, port, path, no-login/query/fragment rules are identical. `take_foreign` removes any other `mattermost://` open request from the frame output (so it is never handed to the system) and returns a status note naming the (sanitised) host.
- **FR-004** (superseded by spec 056: the registration was in fact already in the bundle script, and 056 adds the handler): the bundle was meant NOT to claim the `mattermost` scheme (no `CFBundleURLTypes`) until the Apple-event handler exists: claiming it now would take links away from the official Mattermost Desktop and do nothing with them.
- **FR-005**: `ws_loop` emits `WsEvent::Retry(n)` per failed attempt (`n` in a row; a link that worked and then dropped counts 1) and `Connected` resets it. The banner shows when `desktop::connection_lost(n)` (n >= 3).
- **FR-006**: `App::logic` (eframe runs it, without a UI pass, while the window is minimised or occluded, whenever a worker calls `request_repaint`, which every event does) drains events, advances the app clock and updates the badge; the window counts as unfocused there.

## Known limits

- Opening a `mattermost://` link from outside the app: done in spec 056 (Apple-event handler in `url-handler/`, scheme registered in the bundle).
- The click wait thread may stay blocked if macOS never reports an ignored banner; the cap of 8 bounds this.
- Taskbar badge on Windows/Linux, tray icon: not done.
