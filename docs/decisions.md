# Decisions

- Tray icon: the `tray-icon` crate on all three systems, not our own Win32/AppKit/D-Bus code. Why: no new `unsafe`, no GTK on Linux. Undo: drop the dependency and `src/tray.rs`.
- "Closing the window hides it" is its own switch, not implied by the icon. Why: someone may want only the unread icon. Undo: remove `close_to_tray` and use `tray`.
- The Dock icon stays while the window is hidden on macOS. Why: it keeps the badge and a way back. Undo: set the activation policy to accessory when hiding.
- Close to tray is disabled on Wayland. Why: a hidden window cannot be shown again there. Undo: change `tray::can_hide_windows`.
- A full-screen window only leaves full screen on the first close. Why: hiding it leaves an empty Space on macOS. Undo: remove that branch in `close_guard`.
- Start at login uses a LaunchAgent (not `SMAppService`), `reg.exe` (not a registry crate) and an autostart file. Why: no `unsafe`, no dependency, works unsigned. Undo: replace `src/autostart.rs`.
- Start at login opens the window normally, with no "start hidden" option. Why: not asked. Undo: add a flag to the startup entry and hide on the first frame.
- Both new switches and the login switch are per computer (config file), not server preferences.
