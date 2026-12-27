# Feature Specification: Channels and group messages

**Feature Branch**: `feat/channels` (bead `mtl-3pp`)
**Status**: Implemented. Channel management, group messages and the live events run against the test server (docs/testing.md).

## User Scenarios & Testing

### User Story 1 - Find and join a channel (Priority: P1)
Ctrl/Cmd+Shift+L or the sidebar button opens a window listing public channels of this team that I have not joined, with their purpose. Typing filters (server search after a 350 ms pause). **Join** joins, opens the channel and refreshes the sidebar.

**Acceptance Scenarios**:
1. **Given** the window opens, **Then** "Loading…", then the first 200 channels (by display name), more as the list is scrolled (200 per page, at most 5000 kept, then a note), "No channels to join", or the server's reason.
2. **Given** I type, **When** I stop for 350 ms, **Then** the server's search for those words replaces the list; an answer for older words or another team is dropped.
3. **Given** I click Join, **Then** buttons are off until the answer; on success the window closes and the channel opens; on failure the reason shows in the window.

### User Story 2 - Create a channel (P1)
A tab with name, optional purpose and a Private box. The web name is derived from the name. Success opens the channel; failure (name taken, no permission) shows the server's reason and keeps the form.

### User Story 3 - Leave or archive (P1)
**Leave** and **Archive** in the top bar of a public or private channel, each behind a confirmation window. Archive asks for the channel's name to be typed. Afterwards the channel leaves the sidebar and town square (else another channel) opens.

### User Story 4 - Group message (P1)
The tab was replaced by the Direct Messages window (spec 069): search people, pick 1 to 7, open the direct or group message (`POST /channels/group` returns the existing one for the same people). The Browse window has a "Direct messages..." tab that opens it.

## Requirements

- **FR-001**: `GET /teams/{t}/channels?page&per_page=200` (up to 5 pages, on its own thread so the worker is not held), `POST /teams/{t}/channels/search`, `POST /channels/{id}/members` then `GET /channels/{id}`, `POST /channels`, `DELETE /channels/{id}/members/{me}`, `DELETE /channels/{id}`, `POST /channels/group`. Ids are checked with `safe_id`; refusals carry the server's `message` (`Client::explain`).
- **FR-002**: The URL name (`slug`): lowercase `a-z 0-9 _ -`, other runs become one `-`, trimmed of `-` and `_`, 64 characters at most, 2 at least; otherwise a made-up `channel-<hex>`. Display name 1 to 64 characters, purpose at most 250. A name that is taken is refused by the server and shown.
- **FR-003**: Server text (names, purposes, errors, usernames) is cleaned and length-capped (`clean_to`) and drawn as plain text.
- **FR-004**: Browse answers are keyed by (team, terms, page, request number); people answers by the typed words; both dropped if they do not match the window's current ask. Answers after sign-out are ignored; a team switch closes the windows.
- **FR-004a**: Browse pages: `GET /teams/{id}/channels?page=N&per_page=200` (page from 0, the server caps `per_page` at 200 and sorts by display name); the next page is requested when the visible rows come within 30 of the end, one at a time. A short page ends the list. The search (`POST /teams/{id}/channels/search`, term only) is not paged by the server: its rows are sorted by name and capped like the list. Rows are capped at 5000 with a note. A queued job of an older request is skipped; a page that adds no new row ends the list; any failure (a 401 too) is an ordinary failed page (**Try again**).
- **FR-005**: Both windows are modals: they are in `chan_modal()`, which feeds `other_modal`, `sw_open` and the posts' `modal_open`, so composer keys, Cmd+K and Cmd+Shift+F do not act through them.
- **FR-006**: Requests run on the single worker (FIFO), so a channel-list refresh sent earlier is always answered before the answer to a join/leave and cannot bring a left channel back. Leave/Archive removes the channel locally, then refreshes from the server.

## Out of scope (beads)

Archived channels (list, unarchive), adding people to a channel, editing a channel, private channel browsing for admins, group members shown by name in the sidebar label (the server's display name is used).

## Live membership (bead mtl-3pp.1)
`user_added`, `user_removed` and `channel_deleted` set the throttled channel refetch. Payloads (checked against the server's `channel.go`): `user_added` = `user_id`, `team_id` (the channel-scoped copy omits the added user; the user-scoped copy goes to them); `user_removed` to the removed user = `channel_id`, `remover_id` and no `user_id` (the channel-scoped copy has `user_id`, `remover_id`); `channel_deleted` = `channel_id`, `delete_at`. An event naming another user or team is ignored. A channel is "gone" when it was in the last server list and is not in the new one (a channel opened here before an older list arrives is kept). If it was open, the next channel opens (or the view empties), the status line says "That channel was removed, archived or deleted." (the list omits archived channels, so an archive by someone else looks the same) and unsent text is dropped with a note; unread marks, drafts, attachments and a confirmation for it are forgotten. Leave/archive here share the same cleanup (`leave_current`, `forget_channel`).
