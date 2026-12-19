# Feature Specification: Load earlier messages

**Feature Branch**: `feat/history-paging` (bead `mtl-91z`)
**Created**: 2026-12-19
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - Read further back (Priority: P1)

Opening a channel shows the newest 60 messages. If there may be more, a "Load earlier messages" button sits above the oldest one; each click loads the 60 before it.

**Acceptance Scenarios**:
1. **Given** a channel with more than 60 posts, **Then** the button is shown; **Given** a channel with fewer, **Then** it is not.
2. **When** clicked, **Then** the previous 60 posts are added above, nothing is duplicated, the button shows "Loading…" meanwhile, and disappears once a page comes back short.
3. **Given** earlier messages were loaded, **When** new messages arrive live, **Then** the earlier ones are never trimmed away while the channel stays open.
4. **Given** the load fails, **Then** the error is shown and the button can be clicked again.
5. Switching channel resets the state; a late answer that does not match the request we are waiting for (different channel, or a different starting post) is ignored.

## Requirements

- **FR-001**: Paging uses the server's `before=<post id>` parameter with the oldest loaded post.
- **FR-002**: "More available" is inferred from a full page (60); one extra click at the very start of history may return nothing.
