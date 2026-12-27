# Feature Specification: Profile card and my own profile

**Feature Branch**: `feat/profiles` (beads `mtl-d0x`, `mtl-34w`)
**Status**: Implemented: card (with local time, last online, Add to channel; also from member lists), own profile text fields and picture. Username, email and password are changed in Settings > Security (bead mtl-9t9, mtl-qm5n).

## User Scenarios & Testing

### User Story 1 - Look someone up (Priority: P2)

Clicking a person's picture or name in the message list or thread panel opens a small modal card: large picture, name (first + last, else nickname, else username), `@username`, nickname, position, email, presence; buttons Message, Mention, Copy @username.

**Acceptance Scenarios**:
1. The card opens at once with the picture and the known `@username`; the full profile (`GET /users/{id}`) and presence (`POST /users/status/ids`) are requested on their own threads and fill in when they arrive.
2. Only what the server returns is shown: an empty email (privacy setting) or position is not shown at all.
3. Message opens/creates the direct channel (`POST /channels/direct`) and closes the card; if the server refuses, the reason is shown on the card and nothing else is reset (no busy flags).
4. Mention appends `@username ` to the message box (space before it if needed) and closes the card; only usernames made of letters, digits `.` `-` `_` can be mentioned or copied.
5. An answer for a card that was closed, or for another person, is dropped.
6. Clicking my own name opens my profile window.

### User Story 2 - Edit my profile (Priority: P3)

"Your profile" (click my name in the sidebar footer, or the status menu) shows my picture, `@username`, email, and four boxes: first name, last name, nickname, position. Save sends `PUT /users/me/patch` with only the changed fields.

**Acceptance Scenarios**:
1. Save is disabled until something differs (after cleaning and trimming).
2. While saving the boxes are disabled; a refusal shows the server's reason in the window, which stays open with the text kept; success closes the window and updates my details.
3. A success answer after the window was closed still updates my details; a refusal after it was closed is ignored.

## Requirements

- **FR-001**: Every server string is cleaned with `clean_to` (control and invisible characters dropped), trimmed and cut (name parts 64, position 128, email 128, username 64); shown as plain text, never markdown.
- **FR-002**: `Me` reads the new fields leniently (missing, `null` or non-text is empty, each cut to 300 characters) so no odd value breaks sign-in or name lookups.
- **FR-003**: Ids are checked with `safe_id`; requests run on their own threads and report failure through their own events (`Evt::Profile`, `ProfileDmFailed`, `MyProfile`).
- **FR-004**: The windows count as modals (`profile_modal()`) in every modal guard; they are closed on sign-out and team switch.
- **FR-005**: `App::open_profile(id)` is the entry point for other lists (members list of the channel-details work).

## Out of scope

Of this spec; all of it was built later: changing the picture, local time, custom status (spec 051), a members list (spec 032), editing username, email and password (the Security window).
