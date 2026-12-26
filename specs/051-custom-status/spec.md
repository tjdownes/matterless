# Feature Specification: Custom status and timed Do Not Disturb

**Feature Branch**: `feat/custom-status` (bead `mtl-bvu`)
**Status**: Implemented. Set with an end, without one, cleared, from the recent ones, and seen on other devices: run against the test server (docs/testing.md).

## User Scenarios & Testing

### User Story 1 - A custom status (Priority: P2)
From the status menu (dot on my picture) I choose **Set a custom status...**, pick an emoji, type up to 100 characters and choose when it clears. It shows after my name in the sidebar (tooltip: the text) and on my profile card for others.

**Acceptance Scenarios**:
1. Set sends `PUT /users/me/status/custom` `{"emoji","text","duration","expires_at"}` (RFC 3339 UTC); without an emoji `speech_balloon` is sent. On success the user is read again; a refusal shows its reason in the window.
2. A status whose `expires_at` has passed is not shown (local clock). A timed status without a readable time is not shown.
3. **Clear custom status** sends `DELETE /users/me/status/custom`; shown cleared at once, undone by re-reading me if refused.
4. Another person's status is read from `GET /users/{id}` (`props.customStatus`, a JSON string) when their card opens, and from `user_updated` events that carry `props`.

### User Story 2 - Timed Do Not Disturb (Priority: P2)
The menu entry **Do not disturb** has Don't clear, 30 minutes, 1 hour, 2 hours, Tomorrow (9:00 next morning, local). It sends `PUT /users/{me}/status` `{"user_id","status":"dnd","dnd_end_time":<unix seconds>}`; the menu shows "until HH:MM". While on, no desktop notification is shown; unread marks and badges still count.

5. "This week" ends at the end of the coming Sunday (23:59:59 local; on a Sunday, that day). The web app uses the end of the week per locale, so for some locales it may differ.
6. A status that is only a custom emoji (no text) shows as `:name:` and can be changed or cleared from the menu. Names like `wave::skin-tone-3` (as the web app stores them) are read and shown as the base emoji.
7. After a set, the PUT is the success signal; reading me again is best-effort (otherwise the status sent is shown). The dialog opens with "Don't clear" for an existing status that never expires, else "Today".
8. Do Not Disturb follows the server: the presence poll and `status_change` carry `dnd_end_time` for my own status; a non-DND answer clears the end; DND with no known end never expires locally and keeps silencing popups.

## Requirements
- **FR-001**: Text from the server is cleaned (`clean_to`) and bounded; the emoji name must pass `valid_emoji_name`; the props string over 4096 bytes is ignored.
- **FR-002**: A `user_updated` without `props` never clears a status.
- **FR-003**: Pure logic (parse, expiry, end times, bodies, DND state, labels) lives in `src/custom_status.rs` with tests; `notify::should_show` takes the DND flag.
- **FR-004**: The dialog counts as a modal (`profile_modal`), so every modal guard covers it.

## Out of scope / deferred
Custom emoji pictures in a status. (Built later: a date-and-time "clear after", the `recent_custom_statuses` preference, a status in the direct-message list and message headers, a DND end time set on another device.)
