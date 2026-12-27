# Feature Specification: Edit and delete your own messages

**Feature Branch**: `feat/edit-delete` (beads `mtl-r9s`, covers `mtl-wax`)
**Status**: Implemented

## User Scenarios & Testing

### User Story 1 - Fix a typo, remove a message (Priority: P1)

Hovering over one of your own messages shows **Edit** and **Delete** next to Reply. Edit turns the message into a text box (Enter saves, Shift+Enter is a new line, Esc cancels). Delete asks for confirmation. Edited messages show "(edited)". When anyone else edits or deletes a message, you see it happen live.

**Acceptance Scenarios**:
1. **Given** my message, **When** I click Edit, change the text and press Enter, **Then** it updates for me and (live) for everyone else, with "(edited)".
2. **Given** an edit that the server refuses, **Then** the old text comes back, my text returns to the editor (or is shown in the message line if the post is no longer on screen) and the server's own reason ("edit time limit exceeded", "no permission") is shown. While an edit is in flight the new text is already shown, so the message cannot be edited again from stale text.
3. **Given** my message, **When** I click Delete and confirm, **Then** it disappears everywhere; Cancel or Esc does nothing.
4. **Given** someone else's message, **Then** only Reply is offered (the server enforces permissions; admins editing others' posts is out of scope).
5. **Given** a message edited or deleted by someone else while I look at the channel or an open thread, **Then** it changes or disappears without reopening the channel; deleting the open thread's root closes the panel.
6. An unchanged edit just closes the editor; an emptied edit is not sent (use Delete).

## Requirements

- **FR-001**: Edit uses `PUT /posts/{id}/patch`, delete `DELETE /posts/{id}`; live changes come from the `post_edited` and `post_deleted` WebSocket events.
- **FR-002**: Applying an edit or delete is idempotent (our own request and the live echo both arrive).
- **FR-003**: Editor and confirmation are dropped on channel switch, team switch and sign-out.
7. **Given** a message deleted by someone while I was disconnected, **Then** it is gone after the refresh (a refetch drops held posts inside its time range that the server no longer returns, and a reconnect asks `GET /channels/{id}/posts?since=` for the posts deleted meanwhile), and a fetch that started before the delete cannot bring it back.
8. **Given** a message I am editing is deleted or edited by someone else, **Then** I am told (my text is not silently lost or overwritten).
9. The delete confirmation shows the start of the message it refers to.
