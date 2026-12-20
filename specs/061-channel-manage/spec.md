# Feature Specification: Channel management

**Feature Branch**: `feat/channel-manage` (beads `mtl-7c6`, `mtl-3pp.2`)
**Status**: Implemented, unit-tested only (pure rules and the websocket parse). The windows and the API calls have not been run against a real server.

## User Scenarios & Testing

### User Story 1 - Rename (P1)
In the Details window of a public or private channel: display name and web name boxes. **Rename...** is on only when something changed and both names pass the server's rules (display 2 to 64 characters; web name 2 to 64 of `a-z 0-9 _ -`, starting and ending with a letter or digit). A confirmation names the old and new names (and warns that a new web name breaks old links). Only changed fields are sent (`PUT /channels/{id}/patch`). A refusal is shown in the window.

### User Story 2 - Public or private (P1)
**Make private...** / **Make public...** (not for town square) confirms, then `PUT /channels/{id}/privacy`. Permission is not guessed: the server's refusal is shown. The sidebar copy of the channel is updated and the list is refetched.

### User Story 3 - Archived channels (P1)
An **Archived channels** tab in the browser (`GET /teams/{id}/channels/deleted`, first 200) with **Restore...** and a confirmation (`POST /channels/{id}/restore`). The restored channel is not opened; the list is refetched and a status line says so.

### User Story 4 - Live updates (P2)
`channel_updated`, `channel_converted` and `channel_restored` events refetch the current team's channel list.

## Requirements
- **FR-001**: Every write needs a confirmation that names what changes; server errors are shown in the window, or the status line when it is closed.
- **FR-002**: Server text is cleaned (`clean_to`, `one_line`); ids go through `safe_id`; late answers after sign-out are dropped (`Out` gate and `logged_in`); answers for another window (`win`) or team are dropped.
- **FR-003**: Windows sit in `chan_modal()`; colours come from `pal()`.

## Out of scope
Permanent delete (deliberately left out), converting group messages to channels, channel member roles, more than 200 archived channels.
