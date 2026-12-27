# Feature Specification: Accessibility pass

**Feature Branch**: `feat/a11y`
**Status**: Implemented. Names, roles, window titles, the Tab walk, focus visibility and contrast are covered by tests over every demo scene (`src/a11y.rs`); nobody has used it with a screen reader yet (`mtl-0w0`, `docs/a11y-checklist.md`).

## User Scenarios & Testing
1. **When** I use a screen reader, **Then** painted controls (sidebar rows, avatars, quick-bar buttons, picker cells, list rows, status dot) have a role and a name with their state, built from cleaned names (`clean_to`).
2. **When** a message arrives in the open channel, or the connection drops, **Then** it is announced (AccessKit live region).
3. **When** I use only the keyboard, **Then** Tab reaches each message, its action bar appears and its buttons are the next stops; Cmd+/ lists every shortcut; Esc closes every window.
4. **When** I pick a larger text size or turn animations off, **Then** the window scales, or animated emoji and GIFs show their first frame.

## Requirements
- **FR-001**: `a11y::contrast` (WCAG 2.x). A test checks every text/background pair of `DARK` and `LIGHT` against 4.5:1 (3:1 for status dots); decorative borders, `strong`, avatar initials and disabled controls are exempt (listed in the test).
- **FR-002**: egui's hyperlink colour is the palette accent.
- **FR-003**: Settings gains `text_size` (egui zoom factor 0.9/1.0/1.15/1.3) and `still_images`, both `#[serde(default)]` and lenient.
- **FR-004**: `settings::still()` (thread-local, like `pal()`) makes `Anim::at` and `custom_emoji::State::texture_at` return the first frame and ask for no repaint.
- **FR-005**: With a screen reader connected, every message of a channel or thread of up to 2,000 is in the tree by name; only those near the view are laid out. A message out of view scrolls into view when the reader or the focus moves to it, and stays the same node (tested headless; mtl-uzss).

## Out of scope / known gaps
Focus order is drawing order; a message is registered before what is in it, so Tab visits the message, its own links and buttons, then its bar. Shift+Tab goes back the same way but skips the bar, which is drawn only while the keyboard is on the message (known limit). No high-contrast theme. The native video helper window is not accessible.
