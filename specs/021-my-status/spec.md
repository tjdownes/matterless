# Feature Specification: Set my own status

**Feature Branch**: `feat/my-status` (bead `mtl-bvu`; custom status text/emoji and "clear after" are not done)
**Status**: Implemented: online, away, do not disturb, offline.

## User Scenarios & Testing

### User Story 1 - Change my presence (Priority: P2)

At the bottom of the sidebar my picture has a dot showing my status. Clicking it opens a menu: Online, Away, Do not disturb, Offline. The dot changes at once; others see it through their presence dots.

**Acceptance Scenarios**:
1. After sign-in the dot shows what the server says (Online until the answer arrives).
2. Choosing an entry sends it; answers that were already on their way for my own id are ignored for 5 seconds so the dot does not flicker back; if the server refuses, the reason is shown (without touching other running actions) and the real status is asked for at once.
3. Hovering the dot says the status and "Click to change".

## Requirements

- **FR-001**: `PUT /users/{my id}/status` with `{"user_id", "status"}`; only the four known values are ever sent; the id is checked with `safe_id`.
- **FR-002**: My own id is part of the periodic presence request.

## Out of scope

Custom status text and emoji, expiry ("clear after"), do-not-disturb end time, status of other apps/devices.
