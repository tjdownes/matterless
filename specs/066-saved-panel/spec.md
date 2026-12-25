# Feature Specification: Saved and Pinned windows

**Feature Branch**: `feat/saved-panel` (bead mtl-8k8)
**Status**: Implemented; filter, sort, fold and paging rules are unit-tested (`src/savedlist.rs`); the drawing has not been seen on a real screen.

## Diagnosis (owner: "placeholders instead of content")
The old window (`src/pins.rs`) turned each post into a `SearchRow` holding `one_line(message)`: the first 400 characters, whitespace collapsed, cut to 160, "never markdown". The post itself was dropped, so:
- a post with only a video, picture or file has an empty message and drew an empty line under its header (the "placeholder");
- attachments, link previews, reactions and formatting were never drawn at all;
- nothing in the window ever asked for pictures or avatars (`want_files` and `want_avatars` are filled only by `draw_post`, which this window never called);
- only the first 50 saved posts were fetched, with no way to page.
The server answer was fine (`GET /users/me/posts/flagged` returns full posts with `metadata.files`); the data was thrown away.

## User Scenarios & Testing
1. **Given** a saved message with only a video, **Then** its row shows the poster with play, like the channel.
2. **Given** words in the search box, **Then** only messages containing all of them in text, author, channel or file names remain, and the count reads "n of total".
3. **Given** more than 50 saved messages, **Then** Load more adds the next page, up to 500.
4. **Given** Unsave (button or Delete), **Then** the row goes at once, Undo brings it back, and a server refusal restores the mark.

## Requirements
- **FR-001** Rows are drawn with `draw_post` (no second renderer); its picture and avatar requests are served in the same frame (`pins_ui` runs before the request loops in `update`). Picture and video clicks open the existing viewer and player; files use Save/Open.
- **FR-002** Window: `settings::shell_sized`, fixed 1000 x 760 (smaller only on a small screen); it never resizes while loading.
- **FR-003** Pure rules in `savedlist.rs`: `fold` (case and Latin accents), `select` (AND of up to 8 words of 64 characters over at most 4000 characters of text plus names; channel, author, has file/picture/video/link, age; sort), `append` (safe ids, no duplicates, at most 500).
- **FR-004** Per frame cost: the filtered rows are cached by (filters, data revision, known names); only rows in view are drawn, heights are measured and remembered per width.
- **FR-005** Saved shows only posts still marked (`pins.flags`), which gives optimistic unsave and rollback for free. A save or unsave on another device (`preferences_changed`, `preferences_deleted`, category `flagged_post`; mtl-2u7) changes the marks, and a new one reads the first page again. Live `post_edited` and `post_deleted` update both windows; an unpin removes the row from Pinned.
- **FR-006** Hostile input: ids pass `safe_id` before they are kept; names go through `clean_name`; the query is limited to 200 characters.

- **FR-007** Keys act only while no dialog drawn above the window is open; Delete needs a chosen or clicked message and no focused text field. Undo only exists when an unsave request was sent, saves explicitly, and is dropped once the message is marked again. The list scroll is salted per opening and returns to the top when a filter changes.

## Out of scope / deferred
- Highlighting matches inside the drawn text (the row is `draw_post`, which has no highlight hook).
- Reactions, editing, pinning and deleting from the window: `PostView.lean` hides them (only Save, Reply, Copy text, Copy link remain).
- Sorting by when saved (Mattermost keeps no such time).
