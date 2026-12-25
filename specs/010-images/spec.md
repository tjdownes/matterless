# Feature Specification: Attached images and files

**Feature Branch**: `feat/images` (bead `mtl-f7r`)
**Status**: Implemented (downloads and uploads are separate beads)

## User Scenarios & Testing

### User Story 1 - See pictures that were attached (Priority: P1)

An image attached to a post (from the post's file metadata) is shown under the message at a sensible size; clicking it opens a larger view. Other attachments (documents, archives, video) are listed as a plain "name (size)" line.

**Acceptance Scenarios**:
1. **Given** a post with an image attachment, **Then** space for it is reserved immediately (from the width and height the server reports), a placeholder shows while it loads, then the picture.
2. **When** the picture is clicked, **Then** a larger view opens (Esc or a click outside closes it) with the file name and size.
3. **Given** a failed or refused picture, **Then** it falls back to the file line; nothing else changes.
4. **Given** a non-image attachment, **Then** a "name (size)" line, never a link or a download.
5. **Given** many pictures, **Then** at most 16 decoded pictures are kept when they are not on screen; ones drawn in the last frames are never evicted, so there is no refetch loop; failed or loading entries are never evicted. A failure that may pass (network, 408, 429, 5xx) is tried again after 30 s, 2 min and 10 min; other failures are not retried.
6. Only pictures that are visible (inside the scroll area's clip rectangle) request anything, in the channel and in the thread panel.
7. A broken or malformed attachment entry in the server's data is skipped, never breaking the message list.
8. A picture is shown at its own aspect ratio inside the reserved slot; the slot width never exceeds the space available.

## Requirements

- **FR-001**: Pictures are fetched only from the signed-in server (`GET /api/v4/files/{id}/preview`) with the session token. Nothing else is fetched: images that merely appear in message text stay links.
- **FR-002**: Only PNG and JPEG are decoded (WebP and GIF were added later for emoji and link pictures: specs 037 and 038, and the memory is bounded by `max_alloc` for WebP in `decode_webp` itself); response at most 8 MB; at most 4096 px per side and 96 MB of decoder memory; shrunk to at most 1024 px.
- **FR-003**: Fetch and decode run on the media thread, a panic in a decoder counts as a failed picture.
- **FR-004**: Sizes reported by the server only affect layout and are clamped; a lying size can never produce a huge or invalid area.
- **FR-005**: File names are shown as text with control and invisible formatting characters (bidi overrides, zero-width marks) removed, cut to 120 characters.

## Out of scope

Uploading, saving/downloading files, GIF animation, video (`mtl-w4k`), link preview cards.
