# Feature Specification: User avatars

**Feature Branch**: `feat/avatars` (bead `mtl-hyu`)
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - See who is talking (Priority: P1)

Profile pictures appear next to messages (channel and thread panel) and in the sidebar footer. While a picture loads, or if it cannot be loaded or decoded, the coloured initials are shown as before.

**Acceptance Scenarios**:
1. **Given** a message from a user with a picture, **Then** the picture is shown in a rounded square, after a short load.
2. **Given** a failed fetch, an oversized or malformed image, **Then** initials are shown and nothing else changes.
3. **Given** many messages from one user, **Then** the picture is fetched once.
4. **Given** sign-out, **Then** all avatar textures are dropped.

## Requirements

- **FR-001**: Avatars are fetched only from the signed-in server (`GET /api/v4/users/{id}/image`), with the session token, never from any other host.
- **FR-002**: The response is capped at 1 MB; only PNG and JPEG are decoded; the decoder has hard limits (2048x2048 pixels, 32 MB of memory), so a small file that claims a huge picture is refused; pictures are scaled down to at most 96x96.
- **FR-003**: Fetching and decoding run on a dedicated thread, never on the UI thread, and never block sending messages.
- **FR-004**: A failure of any kind is silent for the user: one retry after 1 s for a failed fetch, never a retry loop; a decoder panic is contained and counts as a failed picture.
- **FR-005**: Pictures are cropped to the middle square before scaling, so nothing is stretched.

## Out of scope

Refreshing a changed picture without re-signing-in; avatars in the switcher and sidebar DM rows; GIF/WebP avatars.
