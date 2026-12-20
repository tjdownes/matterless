# Feature Specification: Pinned and saved messages

**Feature Branch**: `feat/pins-saved` (bead `mtl-mib`)
**Status**: Implemented. Not checked against a live server or on screen (see the commit message).

## User Scenarios & Testing

### User Story 1 - Pin a message (Priority: P2)

Hovering a message shows **Pin** (**Unpin** when it is pinned). The message shows a small "Pinned" marker at once; if the server refuses (for example no permission) the marker goes back and the server's reason is shown. Pins and unpins by other people arrive live.

**Acceptance Scenarios**:
1. A second click on the same message while its request is in flight is ignored (no rollback ambiguity).
2. A live `post_edited` event that only changes the pin does not show "(edited)", even if the server stamps an edit time.
3. While my own request is in flight a live copy of the post cannot undo the click.

### User Story 2 - See a channel's pinned messages (Priority: P2)

The **Pinned** button in the channel's top bar opens a window "Pinned in #channel (N)" listing its pinned messages (up to 100, newest first) with channel, author, time and the start of the text. A click or Esc closes it and stays in the channel.

### User Story 3 - Save messages for myself (Priority: P2)

Hovering a message shows **Save** / **Unsave**; saved messages show a "Saved" marker. **Saved messages** in the sidebar (or Ctrl/Cmd+Shift+S) lists up to 50 of mine for this team and my direct messages; a click opens the message's channel. Which messages are saved is read once per session after sign-in (again when the saved window opens, if that failed).

## Requirements

- **FR-001**: `POST /posts/{id}/pin` and `/unpin`; `GET /channels/{id}/pinned`. Ids are checked with `safe_id`.
- **FR-002**: Saving is `PUT /users/me/preferences` and unsaving `POST /users/me/preferences/delete`, both with `[{user_id: my id, category: "flagged_post", name: post id, value: "true"}]`; the list is `GET /users/me/posts/flagged?per_page=50&team_id=...`; the ids come from `GET /users/me/preferences/flagged_post`.
- **FR-003**: Pin, save, and both list requests run on their own threads with their own result events (`PinResult`, `FlagResult`, `PinnedList`, `SavedList`, `Flags`), so a refusal never resets the busy flags of a send or page load and nothing waits behind an upload.
- **FR-004**: Both changes are shown at once and undone on failure; the click is ignored while the same message's request is in flight. A saved id I changed myself is never put back by an older copy of the server's list.
- **FR-005**: List answers for another channel (pinned) or team (saved), or after the window closed, are dropped. Switching channel or team, or signing out, closes the windows; sign-out also forgets the saved ids.
- **FR-006**: Text in the lists is plain, one line, 160 characters, control and bidi characters removed (`clean_to`); never markdown. Server errors are cleaned and cut. At most 5000 saved ids are kept.
- **FR-007**: Both windows are modals: they block composer keys and the other shortcuts (`other_modal`, `sw_open`, `modal_open`).

## Out of scope

Jumping to the message in the channel, unsave from inside the saved window, saved messages of other teams, live updates of the saved ids when another device changes them (the `preferences_changed` event), the Pin/Save buttons in a very narrow thread panel (they are the first to be dropped when there is no room).
