# Feature Specification: Settings and light theme

**Feature Branch**: `feat/settings` (beads `mtl-8fg`, `mtl-7p4`, `mtl-34w`)
**Status**: Implemented; layout not yet checked by eye (see CHANGELOG)

## User Scenarios & Testing

### User Story 1 - Open Settings (P1)
**Acceptance Scenarios**:
1. **When** I click Settings at the bottom of the sidebar or press Cmd/Ctrl+`,`, **Then** a modal window with Display and Notifications tabs opens; Esc or Close dismisses it.
2. **When** I change an option, **Then** it applies at once and is saved in the config file.

### User Story 2 - Theme, clock, density (P1)
1. Theme Dark (default, unchanged), Light, or Follow system (dark if the system cannot be asked).
2. Clock 12-hour, 24-hour, or follow the system: its own setting on macOS, Windows and GNOME (bead mtl-7h3), else the locale (`LC_ALL`, `LC_TIME`, `LANG`; unknown means 12-hour, as before).
3. Compact density reduces the gap between messages. "Show the time on every message" puts a small time in the avatar gutter of grouped messages.

### User Story 3 - Notifications (P2)
1. App-wide mode on top of spec 044: "As my account is set" (default, no change), "All messages" (never bypasses a muted channel, a channel's own level, or my own posts) or "Nothing" (overrides everything; unread badges unchanged).
2. Optional notification sound (off by default, as before). The sidebar Alerts switch remains a master switch.

## Requirements
- **FR-001**: Settings are stored in `Config.settings` with `#[serde(default)]`; a config without it loads with defaults.
- **FR-002**: All UI colors come from `settings::Palette` (`pal()`); media overlays on black may stay literal.
- **FR-003**: The MATTERLESS_* development options are not exposed in Settings.

## Out of scope
Sidebar options (unread first, grouping), time zone, custom keywords, per-channel notification settings.
