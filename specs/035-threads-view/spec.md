# Feature Specification: Threads view (collapsed reply threads)

**Feature Branch**: `feat/threads-view` (bead `mtl-2no`)
**Status**: Implemented. Not checked against a live server or on screen (see the commit message).

## User Scenarios & Testing

### User Story 1 - List the threads I follow (Priority: P2)

**Threads** at the top of the sidebar, with the number of unread threads, opens a window listing the threads I follow in the current team, newest reply first: author, channel, reply count, last reply time, the first line of the root post, and a dot when there are unread replies. A click opens the thread's channel and the thread panel (a thread in a channel not in my list shows a notice instead).

**Acceptance Scenarios**:
1. A server with collapsed reply threads off (the list answers 400, 403, 404 or 501 on the first page) shows "Your server does not use collapsed reply threads"; the badge is hidden, the Follow button is hidden, nothing else changes.
2. Another failure (network, 5xx) shows the server's reason and a Refresh button.
3. An answer for another team, or older than my last request, is dropped.

### User Story 2 - Follow, unfollow, read (Priority: P2)

The thread panel has **Follow** / **Unfollow** (shown once the state is known: from the list, or from `GET .../threads/{id}` when the panel opens). A row has **Unfollow**. **Mark all read** clears the marks. Opening a thread that has unread replies marks it read. All changes are shown at once and undone (by reading the list again) if the server refuses, with its reason.

### User Story 3 - Stay current (Priority: P3)

`thread_updated`, `thread_follow_changed`, `thread_read_changed` and a reconnect mark the list out of date; it is read again at most every 3 seconds.

## Requirements

- **FR-001**: `GET /users/me/teams/{team}/threads?per_page=25&extended=true&unread=false[&before={thread id}]`; the answer is read leniently (`threads::parse`): missing or odd fields are 0 or empty, unusable ids and deleted root posts are skipped. Text is one cleaned line (`pins::one_line`).
- **FR-002**: `PUT/DELETE .../threads/{id}/following`, `PUT .../threads/{id}/read/{ms}`, `PUT .../threads/read`, `GET .../threads/{id}`; every id goes through `safe_id` (`api::threads_url`, `api::thread_path`).
- **FR-003**: Every request runs on its own thread with its own result event (`ThreadsList`, `ThreadInfo`, `ThreadDone`), so a refusal never resets the busy flags of a send or page load. List answers carry the team and a request number; the state is reset on team switch and sign-out (request numbers keep counting across a team switch).
- **FR-004**: Paging with `before` (the oldest listed thread), at most 200 rows (`ROWS_MAX`); a refresh keeps older loaded rows below a full first page. Follow states are capped at 1000.
- **FR-005**: The window is a modal: it blocks the composer keys and shortcuts (`other_modal`, `sw_open`, `modal_open` via `threads_modal`).
- **FR-006**: Collapsed reply threads are on when the client config's `CollapsedThreads` says `always_on`, or `default_on` / `default_off` with my `display_settings/collapsed_reply_threads` preference deciding (`threads::crt_on`, the server's own rule); decided once at sign-in.
- **FR-007** (when on): channel pages are fetched with `collapsedThreads=true` and live replies are not put in the channel list; channel and membership counts use the `*_root` fields (also `set_unread` and `post_unread`); the channel view and `set_unread` send `collapsed_threads_supported: true`; opening a thread, or a reply arriving in the open one, sends `PUT .../threads/{id}/read/{ms}` (a 404, no membership, is ignored); **Mark as unread** on a reply is `POST .../threads/{id}/set_unread/{post}`; a link to a reply opens its thread, scrolled to the reply; a clicked notification of a reply opens its thread.
- **FR-009** (when on): the title and app badge add `total_unread_mentions` / `total_unread_threads` of the threads list, the team rail adds `thread_count` / `thread_mention_count` of `/users/me/teams/unread`; channels answered one at a time use the root counts too; a followed thread counts as one I took part in for notifications; read marks are sent in order with `set_unread`, at most every 2 s for the open thread, stamped with the later of now and the newest reply.
- **FR-008**: The window has **All** and **Unreads** tabs (`unread=false|true`); opening a row shows the thread at its latest reply.

## Out of scope (beads)

Per-thread unread counts in the thread panel header; a keyboard shortcut; live row updates without a request; following a change of the `collapsed_reply_threads` preference without a new sign-in.
