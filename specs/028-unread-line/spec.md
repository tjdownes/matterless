# Feature Specification: New-messages line and Mark as unread

**Feature Branch**: `feat/unread-line` (bead `mtl-96h`)
**Status**: Implemented. Not checked against a live server or on screen (see the commit message).

## User Scenarios & Testing

### User Story 1 - See where the new messages start (Priority: P2)

Opening a channel with unread messages shows a **New messages** line in the list before the first message I have not seen, and the list starts there instead of at the bottom. A **Jump to latest** button shows while the list is not at the bottom. The line stays until I switch channel (like Mattermost).

**Acceptance Scenarios**:
1. The line is placed from the time I had last viewed the channel, which the server returns when the channel is marked read (`last_viewed_at_times` of `POST /channels/members/me/view`), so it is the state from before the open marked it read.
2. My own messages and notices never start the line. A channel that was never viewed (read time 0) or has nothing newer shows no line, and no line appears later for messages that arrive while I look.
3. If the loaded page does not reach the read time, the line is before the first loaded message ("Load earlier messages" is above it).
4. The line is anchored by time, so loading earlier messages does not move it.

### User Story 2 - Mark as unread (Priority: P2)

**More actions** -> **Mark as unread** makes this message and all newer ones unread (`POST /users/{me}/posts/{post_id}/set_unread`). The line moves to that message (even if it is mine), the channel gets its unread badge, and it stays unread until I leave the channel: new messages in the open channel do not mark it read again. Reopening it shows the line before the first message of someone else from there on (the server does not say the mark was on my own message).

**Acceptance Scenarios**:
1. A second click on the same message while its request is in flight is ignored.
2. A refusal shows the server's reason (cleaned, cut) and changes nothing.
3. The `post_unread` live event (another device marked something unread, or the echo of mine) does the same for the open channel and sets the badge for other channels.
4. The unread refresh after a reconnect or `Members` answer keeps the held channel unread.

## Requirements

- **FR-001**: `unread::line_index` (pure, tested): first shown message with `create_at > boundary`, not a notice, not mine (mine counts only for an explicit mark as unread); boundary <= 0 gives none.
- **FR-002**: The open's read answer and the first page of posts are both needed; the answer is queued before the posts on the one worker, so a missing answer at that point means it failed and there is no line. Later read answers (resync) never move the line.
- **FR-003**: Mark as unread runs on its own thread with its own result event keyed by post id and channel; ids are checked with `safe_id`; an answer after sign-out is dropped.
- **FR-004**: The state (`UnreadState`) is reset on channel open (a request in flight is kept), team switch and sign-out. Alt+Shift+Up/Down is unchanged.

## Out of scope

Scrolling to the line again after "Load earlier", a count in the line's text, Esc to dismiss the line, mark as unread for a whole channel, the mention count after mark as unread being exact (the server's number is used).
