# Feature Specification: Link previews

**Feature Branch**: `feat/link-previews` (beads `mtl-va6`, `mtl-dix`)
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - See what a link is (Priority: P3)
Under a message with links the server has already fetched, a small card shows the site, the title (a link) and a few lines of description.

**Acceptance Scenarios**:
1. **Given** `metadata.embeds` has an `opengraph` entry, **Then** a card with site, title and description (plain text) shows under the message; at most 3 per message.
2. **Given** an entry with odd or missing fields, **Then** it is skipped or drawn with what is usable; the message list never fails.
3. **Given** a `permalink` entry with a post, **Then** a quote (author if known, channel, first line) shows.

### User Story 2 - Preview pictures without exposing me (Priority: P3)
1. A card picture and a linked picture (`image` entry) show a **Load preview image** button; nothing is fetched before the click.
2. After the click the picture is fetched with `GET {server}/api/v4/image?url=<encoded>` (the server fetches it), decoded with the attached-picture limits (8 MB, 4096 px, PNG/JPEG).
3. If the server has no proxy or the picture is unusable, a card stays without a picture; a linked picture says it is not available.
4. The choice is remembered until sign-out (also after the texture is evicted and the message scrolls back).

## Requirements
- **FR-001**: Embed parsing is lenient (like reactions): bad entries are dropped; only the first 12 entries are examined, 3 kept.
- **FR-002**: All server text is plain: whitespace and control/bidi characters removed, title 200, description 300, site 60 characters.
- **FR-003**: Shown addresses must pass `markdown::safe_url` (http/https, no user info, at most 2048 bytes); links open through the existing safe-link filter. Others are dropped.
- **FR-004**: The picture address is sent as one percent-encoded query value; no redirects are followed (token stays on the server).
- **FR-005**: Never any automatic load; no request to a third party from the client, ever.
- **FR-006**: A button click is ignored while a modal is open.

## Out of scope (deferred)
Bot `message_attachment` cards (they live in `post.props`, not in metadata); a larger view of a preview picture; GIF/animated pictures; per-host "always load" setting; cache of preview pictures across restarts.

## Update 2026-12-20 (owner)

The owner's server has the image proxy switched off (`HasImageProxy` false in `/api/v4/config/client`), so the proxy address always answers 400 "cannot be parsed", while the official web app loads the pictures straight from the sites. The app reads that setting at sign-in and, when the proxy is off, loads card pictures directly (public https hosts, same limits), like the official client. With a proxy nothing changes.
