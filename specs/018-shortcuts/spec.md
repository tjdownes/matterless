# Feature Specification: Keyboard shortcuts (first set)

**Feature Branch**: `feat/shortcuts` (bead `mtl-l7d`)
**Status**: Implemented: channel stepping and "edit my last message". Mark all read, the shortcut list and thread navigation (Up / Down and Enter in the Threads window) came later (mtl-l7d; `docs/help.md`).

## User Scenarios & Testing

### User Story 1 - Move between channels with the keyboard (Priority: P2)

**Alt+Up / Alt+Down** open the previous / next channel: channels by name, then direct and group messages by name (the Unreads section is ignored, because opening a channel clears its unread mark and the order would shift under the key), wrapping at the ends. **Alt+Shift+Up / Down** jump to the previous / next channel that has unread messages.

### User Story 2 - Edit my last message (Priority: P2)

With the message box empty and focused, **Up** opens my most recent message in this channel for editing (same editor as the Edit button).

**Acceptance Scenarios**:
1. Stepping wraps, and does nothing when there is no other channel; it is ignored while a modal is open.
2. Up edits my newest message among those the list shows (join notices and replies hidden under a loaded root do not count); if that message has no text (only attachments) the status line says so. Up does nothing when the box has text, attachments, an open suggestion list, an editor already open, or a modal is open.
3. If another message is already being edited, the status line says so and nothing is replaced.

## Requirements

- **FR-001**: Stepping uses the same lists as the sidebar (`sidebar_lists`), so the two cannot disagree.
- **FR-002**: `step_target` is pure and tested (wrap, unread-only, missing current).
- **FR-003**: Edit start is shared with the Edit button (`begin_edit`), keeping its protections for unsaved text.

## Added later (bead mtl-84c0)

Previous / next team (Cmd+Alt+Up / Down), history back / forward (Cmd+[ / ], Alt+Left / Right off the Mac), focus the message box (Cmd+L: the web's Ctrl+Shift+L is Browse channels here), react to the newest message (Cmd+Shift+\\), channel details (Cmd+Shift+I, Ctrl+Alt+I off the Mac; opens only, Esc closes, where the web app toggles). Keys taken from the Mattermost web app (`keyboard_shortcuts.ts`, `team_sidebar.tsx`, `sidebar_right.tsx`, `use_key_handler.tsx`) and the desktop History menu (`history.ts`). History is memory only, 50 entries, cleared on sign-out.

## Out of scope

Rebinding.
