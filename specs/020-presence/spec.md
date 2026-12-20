# Feature Specification: Presence dots for direct messages

**Feature Branch**: `feat/presence` (bead `mtl-ywo`; setting your own status, `mtl-bvu`, is separate)
**Status**: Implemented: other people's presence in the sidebar.

## User Scenarios & Testing

### User Story 1 - See who is around (Priority: P2)

Each direct-message row in the sidebar shows a dot: green filled = online, amber = away, red = do not disturb, grey ring = offline or unknown. It changes live.

**Acceptance Scenarios**:
1. After sign-in the dots of my direct-message partners fill in within a moment, and are refreshed every minute.
2. When someone's status changes, their dot changes as soon as the server pushes `status_change` (not verified for every server version and setting: the minute refresh is the safety net), and everything is asked again after a reconnect.
3. Group messages and channels keep their plain symbols.

## Requirements

- **FR-001**: `POST /users/status/ids`, 100 ids per request, ids that fail `safe_id` are skipped, a failed request is ignored (on its own thread, never an error message).
- **FR-002**: Unknown status text counts as offline; the status text from events is cut to 16 characters; at most 2000 people are kept; state is cleared on sign-out.
- **FR-003**: Only the first 500 direct-message partners are asked about; a poll answer is always kept, live single changes are capped at 2000 people. Each dot has hover text (Online, Away, Do not disturb, Offline) because colour alone is not enough.

## Out of scope

Presence in the message list, in the people search and the quick switcher, setting my own status (done: spec 021), custom status, "last seen".
