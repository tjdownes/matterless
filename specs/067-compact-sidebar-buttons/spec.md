# Feature Specification: Compact sidebar buttons

**Feature Branch**: `feat/compact-sidebar-buttons`
**Status**: Implemented; the texts and the badge cap are unit-tested, the drawing has not been seen on a real screen.

## User Scenarios & Testing
1. **Given** the sidebar, **Then** under the team name one row of four icon buttons shows: magnifier (Jump to…), speech bubbles (Threads), compass (Browse channels), bookmark (Saved messages).
2. **When** the pointer rests on one, **Then** a tooltip appears at once with its name and keys (Cmd on macOS, Ctrl elsewhere).
3. **Given** unread threads, **Then** a pill with the count (99+ above 99) sits on the Threads icon and the accessible name is "Threads, N unread".
4. **Given** a button's window is open, **Then** it is tinted with the accent colour.
5. **Given** Settings > Sidebar "Show text labels on the top buttons" on, **Then** a short word shows under each icon.

## Requirements
- **FR-001** Each button is a real button for screen readers, reachable by Tab in row order, with a focus ring and hover highlight; colours from `pal()`.
- **FR-002** Height depends only on the label setting (30 px icons, 46 px with labels), never on the unread count.
- **FR-003** Actions are the existing switcher / `open_threads` / `open_chans` / `open_saved`; shortcuts are unchanged.
- **FR-004** `Settings::top_labels` defaults off and is read leniently.

## Layout (fix/compact-sidebar-layout)
The row is allocated as one rect (not an egui `horizontal`, which centred the taller cells upwards over the header). 4 pt gap under the header divider plus item spacing (about 7 pt), 6 pt (about 9 with spacing) above the first section. Cells are 34 pt wide (wider when a label needs it), 4 pt apart, starting 10 pt from the left so the 22 pt icon starts at 16 pt; height 32 pt (46 pt with labels). Covered by `icons::tests::top_row_layout`.
