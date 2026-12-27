# Feature Specification: Channel details

**Feature Branch**: `feat/channel-details` (bead `mtl-1b1`)
**Status**: Implemented. The open window follows who joins, leaves or is removed; that runs against the test server (docs/testing.md).

## User Scenarios & Testing

### User Story 1 - See what a channel is (P1)
**Details** in the top bar opens a window: name, type, header, purpose, member count, members (name, presence dot when known). The top bar also shows the header (else the purpose) on one line.

**Acceptance Scenarios**:
1. **Given** the window opens, **Then** "Loading…", then the members sorted by name, or the server's reason with **Try again**.
2. **Given** more than 200 members, **Then** 200 are listed and "Showing 200 of N members" says so.
3. **Given** I switch channel or team, sign out, or the channel disappears from my list, **Then** the window closes; an answer for another channel or an older load is dropped.

### User Story 2 - Edit header and purpose (P1)
In public and private channels two boxes and **Save**; only changed fields are sent (`PUT /channels/{id}/patch`). The server's refusal (no permission) shows in the window; the boxes keep my text.

### User Story 3 - Add and remove people (P1)
Search (2+ letters, 350 ms pause, the existing people search) then **Add** (`POST /channels/{id}/members`). **Remove** asks first (`DELETE /channels/{id}/members/{user}`), not offered for myself (Leave exists). Refusals show the server's reason. After either, the list is reloaded.

### User Story 4 - Direct and group messages (P2)
Participants and header are shown read-only.

## Requirements

- **FR-001**: `GET /channels/{id}`, `GET /channels/{id}/members?per_page=200`, `GET /channels/{id}/stats` (count, best effort), `POST /users/ids` (100 at a time), all on one own thread per load. Ids go through `safe_id`.
- **FR-002**: All server text (names, header, purpose, errors) is cleaned (`clean_to`, line breaks kept only in the header edit box) and drawn as plain text. The edit boxes are limited to 1024 (header) and 250 (purpose) characters.
- **FR-003**: Every request has its own thread and its own result event (`Details`, `Patched`, `MemberDone`), so a refusal never resets another feature's busy flags and nothing waits behind an upload. Loads carry a number; an answer with another number or channel id is dropped.
- **FR-004**: The window is in `chan_modal()` so every modal guard covers it. State is cleared on sign-out, team switch and channel switch.
- **FR-005**: Presence of the listed members is asked once per load through the existing `Statuses` request.

## Out of scope (beads)

Member roles (admin, guest) and changing them, live updates (`channel_updated`, `user_added`, `user_removed`), more than 200 members listed, editing a direct or group message's header, notification preferences per channel, archived channels.
