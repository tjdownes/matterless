# Feature Specification: Sidebar pictures and icons

**Feature Branch**: `feat/sidebar-icons`
**Status**: Implemented; the lead choice and defaults are unit-tested, the drawing has not been seen on a real screen.

## User Scenarios & Testing
1. **Given** a direct message row, **Then** it shows a 20 px round picture (coloured initials until loaded or on failure) and a presence dot at its corner.
2. **Given** a group, public, private or archived channel row, **Then** it shows a member-count badge, globe, lock or box.
3. **Given** Settings > Sidebar "Show profile pictures and icons" off, **Then** the plain glyph list is drawn as before.

## Requirements
- **FR-001** `icons::lead(kind, archived, label, me)` is pure; archived wins over the kind. A group shows the number of other people in its name (split at ", ", without me); a group with no such list (hash name, or one other person) shows a generic people icon.
- **FR-002** Pictures are requested only by rows that are on screen (`ui.is_rect_visible`), through the existing `want_avatars` queue and loader, once per id and at most 20 new requests a frame (the rest are asked again next frame). At most 300 avatars stay decoded: the sidebar's least recently drawn go first (`pictures_to_evict`). The row height and hit area do not change.
- **FR-003** Presence is the existing fetch (`Cmd::Statuses`, chunks of 100 ids, first 499 partners, every 60 s and on `status_change`).
- **FR-004** `Settings::plain_sidebar` (inverted so the default is on) switches it off. Accessible names start with the kind ("direct message with Ann, online").

## Out of scope
Bot tags, favourite stars, a muted icon (muted rows are dimmed).
