# Feature Specification: Favorites and muting

**Feature Branch**: `feat/favorites-mute` (part of bead `mtl-b20`)
**Status**: Implemented. Not checked against a live server or on screen (see the commit message).

## User Scenarios & Testing

### User Story 1 - Favorite channels (Priority: P2)

Right-click a sidebar row, or click **Favorite** in the channel's top bar. The channel moves to a **Favorites** section at the top of the sidebar (above Unreads). A favorite stays in Favorites even when it has unread messages (its badge shows there); other unread channels go to Unreads. If the server refuses, the change is undone and its reason shown.

### User Story 2 - Mute channels (Priority: P2)

**Mute** / **Unmute** in the same two places. A muted channel is drawn dimmed, raises an unread mark only for a mention, and raises no desktop notification (not even for a mention).

**Acceptance Scenarios**:
1. A second click on the same channel while its request is in flight is ignored.
2. A channel list refresh that arrives while my mute request is in flight does not undo the click.
3. Muting clears the channel's existing unread mark unless it has mentions.

## Requirements

- **FR-001**: Favorites are `favorite_channel` preferences (name = channel id, value "true"): `PUT /users/me/preferences` to add, `POST /users/me/preferences/delete` to remove, `GET /users/me/preferences/favorite_channel` once per session (retried at the next channel refresh after a failure).
- **FR-002**: Mute is `PUT /channels/{id}/members/me/notify_props` with `{"mark_unread":"mention"}` (unmute: `"all"`), as the web app does; the server merges it into the other props, so none are sent. Mute state is read from `notify_props` of the member objects (`Member::muted`, lenient: absent, null or odd values mean not muted) at every refresh. `desktop: none` is not set; the client never notifies for a muted channel instead.
- **FR-003**: Requests run on their own threads with their own result events (`FavoriteResult`, `MuteResult`, `Favs`), so a refusal never resets the busy flags of a send or page load. Changes are shown at once and undone on failure. A favorite I changed myself is never put back by the server's list.
- **FR-004**: Ids are checked with `safe_id`; at most 5000 favorites are kept; server text is cleaned and cut (`clean_to`). Sign-out forgets both sets.
- **FR-005**: Sections: `favorites::section_of`; unread counting for muted channels: `favorites::counts_unread`; notification: `notify::should_notify` has a `muted` argument.

## Out of scope (beads)

A per-channel "Notify me about" level (all / mentions / nothing); live updates from `preferences_changed` and `channel_member_updated`; custom categories.
