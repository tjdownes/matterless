# 076: Tray icon and start at login

**Status**: Implemented on macOS; the Windows and Linux parts are only built and unit-tested in CI.

Bead `mtl-dm6`.

## What

- Three settings, all off by default: a tray (menu bar) icon; closing the window hides it (needs the icon); start at login.
- The icon shows the same state as the app badge (mention count, unread dot, nothing) and has Open, Settings and Quit.
- Closing the window hides it only when the second switch is on, an icon exists and the desktop shows it. Every real quit (icon menu, Cmd+Q, Dock, update restart, Admin console "Discard") quits, and still asks about unsaved Admin console input.
- While hidden, nothing is marked read; showing the window reads the open channel and thread (unless marked unread by hand). A sign-out by the server shows the window.
- A hidden window is brought back by the icon, a second launch, a Dock click, a `mattermost://` link or a notification click.

## How

- `src/tray.rs` (icon, hide and show), `src/autostart.rs` (startup entry); `tray-icon` for all three systems (Linux: StatusNotifierItem over D-Bus, no GTK). The badge picture is `taskbar_badge::overlay_bitmap`.
- Start at login: LaunchAgent plist, `HKCU ...\Run` through `reg.exe`, or an XDG autostart `.desktop` file. An AppImage registers the AppImage file.

## Limits

- Wayland cannot hide a window: the close-to-tray switch is disabled there.
- The startup entry is written when the switch changes and not refreshed; the switch does not read back what the system's settings did to it.
- Starting at login opens the window (no "start hidden" option).

## Not tried

Windows and Linux (CI compiles and tests them only); an actual logout and login on any system; the icon's menu and clicks by hand; a Dock click on the hidden window.
