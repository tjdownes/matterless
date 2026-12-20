# Feature Specification: Autocomplete from the server, and in thread replies

**Feature Branch**: `feat/autocomplete` (bead `mtl-7ct`)
**Status**: Implemented; compiled and unit-tested only (the list, focus and keys have not been seen on screen).

## User Scenarios & Testing
1. **Given** I type `@al` in the channel box or a thread reply box, **Then** a list of up to 8 rows shows: @channel/@all/@here, people of this channel, people seen in this session, other people the server finds.
2. **Given** I type `~to`, **Then** my channels that match come first, then other channels the server finds.
3. **Given** I type `:smi` (2+ letters) or `/` as the first word, **Then** emoji or slash commands are listed, in both boxes.
4. Up/Down choose, Tab or Enter insert (`@name `), Esc closes, a click inserts; with no list open Enter sends. Nothing opens while another window is open.
5. **Given** I switch channel, team or close the thread, **Then** the list closes and an answer that was on its way is not used.

## Requirements
- **FR-001**: Word detection, ranking, caps, name checks and replacement are pure functions in `src/complete.rs` with unit tests (`token_at`, `mention_items`, `append_new`, `person_item`, `channel_item`, `apply`).
- **FR-002**: `@` asks `GET /users/autocomplete?in_team=&in_channel=&name=`, `~` asks `GET /teams/{team}/channels/autocomplete?name=`; ids go through `safe_id`, the typed word is percent-encoded and at most 32 characters. One request per pause of 150 ms, on its own thread (`Cmd::Complete`, `Evt::Completed`).
- **FR-003**: Each request has a number; only the answer to the latest one is kept, and it is only used for the same kind, prefix and channel. A failed request is an empty answer.
- **FR-004**: Server data is hostile: a user or channel name is offered only if it is 1 to 64 plain word characters; descriptions are cut to 40 characters; at most 20 entries are read from an answer and 8 rows are shown. Names and channel ids from the answer are never used as ids.
- **FR-005**: The list is rebuilt only when the word changed or the server's answer came (the highlighted row is kept). Rows are labelled for screen readers and the count and highlighted row are announced (`a11y::announce`). Colours come from `pal()` through the ordinary widgets.
- **FR-007**: When the server answer rebuilds the rows, the highlight stays on the row with the same insert text (else the first), so a late answer never changes what Enter inserts. At most 2 completion requests run at once; a third is answered empty at once. Labels are cleaned of control, bidi and zero-width characters.
- **FR-006**: One list at a time, owned by the box that has focus (`Comp.thread`); the other box never closes it by accident.

## Out of scope
A caret-anchored popup (the list floats above the box and does not move the layout), skin tones, `@` completion of user groups, a cache of earlier answers (only the last one is kept).

## Amendment (spec 062 work)
- **Click on a row** (bug: nothing inserted for people and emoji): pressing a row takes the focus from the text box, and the old code closed the list in the same frame, before the click was complete. The list now stays while the pointer is pressed on, or was just released over, its rectangle (`pointer_on_list`), and the insertion happens on the next frame as before. Not verified on a real screen; the replacement itself is unit-tested for people, emoji and channels with multibyte neighbours.
- **Visibility** (FR-008): `~` rows come from my own channel list (public and private channels I am in, not archived; never direct or group messages) and from `GET /teams/{team}/channels/autocomplete`, which the server limits to public channels and private channels I belong to. No `include_deleted`, no admin listing is ever used for completion. Archived channels in the server answer are dropped (`delete_at`), only kinds `O` and `P` are kept. `@` rows from the server skip deactivated accounts (`delete_at != 0`). The server enforces who may be seen; the client does not widen it. Unit-tested (`parse_completable_channels`, `parse_people`, `local_channels`).
- `~name` in a sent message is a link to the channel when its URL name is in my channel list (case-insensitive); `#` is a hashtag in Mattermost, so the app keeps `~`. The renderer code was already doing this and is unit-tested; why the owner's `~diy` was not clickable could not be reproduced without a server.

