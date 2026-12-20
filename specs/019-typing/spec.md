# Feature Specification: Typing indicators

**Feature Branch**: `feat/typing` (bead `mtl-a6w`)
**Status**: Implemented for channels, direct and group messages. Typing in a thread's reply box is neither sent nor shown.

## User Scenarios & Testing

### User Story 1 - See who is typing (Priority: P2)

Above the message box: "alice is typing…", "alice and bob are typing…" or "Several people are typing…". It disappears after 6 seconds without a sign, or when that person's message arrives.

### User Story 2 - Let others see me typing

While I type in the channel's message box, the server is told at most every 4 seconds (never for an empty box).

**Acceptance Scenarios**:
1. Someone else types in the open channel: the line appears and expires by itself (the window repaints once a second while it shows).
2. I type: one request per 4 seconds at most; none when the box is empty.
3. My own typing events (from another device) are not shown.
4. Typing in another channel or in a thread is not shown here.

## Requirements

- **FR-001**: WebSocket `typing` events carry the user in `data.user_id`, the channel in `broadcast.channel_id`, `data.parent_id` for threads; ids are checked with `safe_id`; events with a thread parent are ignored.
- **FR-002**: Sending is `POST /users/me/typing` with `channel_id`, best effort (failures ignored).
- **FR-003**: State is bounded: at most 200 channels with typing, 20 people per channel (the oldest is dropped); expired entries are purged on each event; events older than 6 s on arrival are ignored; cleared on sign-out. The "is typing" row has a fixed height so the list does not jump. "Typing sent" is remembered per channel. Names pass `clean_name`; unknown people show as "Someone" until looked up.

## Out of scope

Typing in thread reply boxes, hiding it for muted channels, showing it in the sidebar.
