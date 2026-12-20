# Feature Specification: The logo in the app and the About window

**Feature Branch**: `feat/logo-in-app` (bead `mtl-ed8`; the logo files are in `assets/logo/`)
**Status**: Implemented. The macOS app bundle (bundle id, `.icns` inside a `.app`) is a separate bead (`mtl-c5a`).

## User Scenarios & Testing

1. The window (and on a Mac the Dock, while running from `cargo run`) shows the matterless icon instead of the default.
2. The login screen shows the logo next to the name.
3. **About** (top of the sidebar, or the link on the login screen) opens a window with the logo, the version, the licence notice (GPL-3.0-or-later, no warranty), a statement that matterless is unofficial and not affiliated with Mattermost, notices for the bundled parts, and the source code address as a link. Esc or a click outside closes it.

## Requirements

- **FR-001**: The 256 px icon is built into the program (`include_bytes!`) and decoded at start; a decode failure only means the default icon / no logo.
- **FR-002**: The About text lives in `about::NOTICES` (tested to carry the GPL statements); the version comes from `CARGO_PKG_VERSION`.
- **FR-003**: About is a modal window and counts in every modal guard (through `chan_modal()`), so keys do not leak to the message box.
- **FR-004**: The source link opens through the app's usual safe link filter (https only).

## Out of scope

A macOS `.app` bundle and Dock icon when launched outside `cargo run`, the Windows `.ico`, a tray icon, the full licence text inside the window (it is in the `LICENSE` file).
