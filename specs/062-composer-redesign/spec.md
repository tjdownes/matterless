# Feature Specification: Message box redesign (icons, early upload, thumbnails, formatting bar)

**Feature Branch**: `feat/composer-redesign` (bead `mtl-y2k`; builds on specs 058 and 057)
**Status**: Implemented; the logic is unit-tested, the drawing and the interaction have not been seen on a real screen or server.

## User Scenarios & Testing
1. **Given** I attach a file (picker, drop, paste), **Then** it uploads at once; its card shows a spinner and bar, then the size. A picture shows a thumbnail.
2. **Given** a file is uploading, **Then** Send is grey with a tooltip; Enter shows a note that clears when the upload is done. **Given** all files are done, **When** I send, **Then** the post carries the file ids and nothing is uploaded again.
3. **Given** an upload fails, **Then** the card shows the error and a click retries; the message cannot be sent until it is retried or removed.
4. **Given** I remove a card (during or after the upload), **Then** a late answer is ignored; nothing is deleted on the server (Mattermost leaves orphans too); a pasted temp file is deleted.
5. **Given** I switch channel while files upload, **Then** each answer finds its own card (per-file id) in the open box, a stashed channel box or a thread box.
6. **Given** a send fails, **Then** text and the uploaded files (ids kept) return to the box.
7. **Given** the **Aa** bar is on, **Then** the formatting buttons and shortcuts edit the Markdown source; **Preview** shows the rendered draft read only.
8. The emoji button opens the emoji picker and inserts `:name: ` at the cursor of the box that asked.

## Requirements
- **FR-001** `attach::Att { path, name, size, uid, channel, up, thumb }` with `Up::{Uploading, Done(id), Failed(msg)}`. `uid` is process-unique and never reused: an answer (`Evt::Uploaded`, `Evt::Thumb`) whose uid is found in no box (removed, or another sign-in) is dropped. `Out` is already gated by the session, so answers after sign-out are dropped too, and the upload thread checks the stop flag before sending.
- **FR-002** `Cmd::Upload` reads the file (`attach::read_file`, 50 MB cap, re-checked), makes the thumbnail (`attach::thumbnail`: png, jpeg, gif, webp by name, decoded with `media::decode`, at most 24 MB / 8000 px / 128 MB working memory, 96 px result, failure means a file icon), sends it as `Evt::Thumb`, then uploads (`POST /api/v4/files?channel_id=`). Only the 96 px thumbnail is kept (as a texture). No byte-level progress: the body is sent in one piece, the bar is indeterminate.
- **FR-003** Caps unchanged: 5 files, 50 MB, symlinks refused, `clean_name`. Commands cannot carry files.
- **FR-004** `attach::gate` decides whether Send may go (`Ready`, `Uploading`, `Failed`); `attach::ids` lists the ids. Pasted files are deleted when their upload succeeds or the card is removed or at sign-out (`attach::forget` only deletes inside the paste folder).
- **FR-005** `src/format.rs` is pure: `apply(kind, text, (start, end)) -> (text, (start, end))` over character indices; any selection is clamped; wrap kinds (`**`, `_`, `~~`, backtick) toggle, line kinds (heading `### `, quote, bullets, numbers) apply to every selected line and skip blank lines in a longer selection, link makes `[text](url)` with `url` selected, code block puts fences on their own lines and removes them from inside a fenced block. `active` says whether the button should be drawn pressed. `insert` puts an emoji at the selection.
- **FR-006** `src/icons.rs`: icons are painter strokes on a 24 grid (no dependency, no unsafe); buttons are 28 px (Send 32), have a widget name, tooltip, focus ring and colours only from `pal()`.
- **FR-007** `src/composer.rs` is shared by the channel box and the thread box: cards, `text_area` (ScrollArea up to 200 px, or the preview), `bar`, shortcuts (only when the box has focus and no window is open): Cmd+B, Cmd+I, Cmd+Shift+X, Cmd+Alt+K, Cmd+Alt+E, Cmd+Alt+C. The channel switcher ignores Cmd+Alt+K. The Aa state is `Settings::format_bar` (`#[serde(default)]`). The preview uses `markdown::prepare` and registers disguised links with the link guard.
- **FR-008** Emoji: the picker is opened with a sentinel post id (`\u{1}channel` / `\u{1}thread`); the pick is inserted at the box's stored selection with `:name: `.
- **FR-009** Status bug: the old "Uploading N file(s)..." status was set at send and never cleared. It no longer exists; the wait/failed notes are cleared by the answer that resolves them.

## Out of scope
Byte-level upload progress, deleting orphaned uploads, a WYSIWYG editor, formatting shortcuts for lists, quote and heading (Cmd+Shift+digit would collide with the team switcher), drag and drop onto the thread box specifically.
