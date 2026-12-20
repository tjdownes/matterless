# Feature Specification: Remember the window size and position

**Feature Branch**: `feat/window-memory` (part of bead `mtl-aer`, desktop basics)
**Status**: Implemented.

## User Scenarios & Testing

Closing the app and starting it again opens the window where and as big as I left it (first start: 1280x800).

## Requirements

- **FR-001**: eframe's `persistence` feature is the switch that makes it save (`persist_window` is on by default and is also set explicitly); `persist_egui_memory` is switched off, so `app.ron` holds only the window key (size, position, maximized, zoom) and no interface state, text or ids. A corrupt `app.ron` is ignored with a warning; restored geometry is clamped to the monitors.
- **FR-002**: Nothing about the account (server, token, drafts) is stored by this; those stay in `store.rs`.
- **FR-003**: New dependencies, all through eframe's `persistence` feature and all MIT OR Apache-2.0: `ron`, `enumn`, `typeid`.
- **FR-004**: The file is `app.ron` in eframe's data folder, which on macOS is the same folder `store.rs` uses (`config.json`, `session.json`, both 0600); help tells people to delete only `app.ron`. On first run eframe may create the folder 0755 and the file 0644 (geometry only) until `store.rs` first writes and sets 0700.

## Out of scope

Tray icon, auto-launch, `mattermost://` links, dock badge, notification click (other parts of `mtl-aer`).
