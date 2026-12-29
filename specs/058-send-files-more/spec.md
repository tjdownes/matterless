# Feature Specification: Send files, more ways (Attach button, paste, thread replies)

**Feature Branch**: `feat/send-files-more` (bead `mtl-pgz`; builds on spec 016)
**Status**: Implemented; unit-tested logic, the UI and the native dialog are not verified against a real server

## User Scenarios & Testing

### User Story 1 - Attach button (Priority: P1)
**Acceptance Scenarios**:
1. **Given** a channel is open, **When** I click **Attach**, **Then** the system file picker opens; chosen files appear as chips under the same rules as dropped files (10 files, 50 MB, no folders, no duplicates).
2. **Given** the picker is open, **Then** it counts as a modal window (no shortcuts or sends behind it) and the Attach buttons are disabled; cancelling adds nothing.
3. **Given** I switch channel (or open another thread) while the picker is open, **Then** the files go to the box the picker was started from, not the one now shown; after sign-out they are ignored.

### User Story 2 - Paste a picture (Priority: P1)
1. **Given** the clipboard holds a picture and no text, **When** I press Cmd+V in a composer (or with no field focused), **Then** a PNG named `image-<date>-<time>.png` appears as a chip in that box.
2. A picture over 32 megapixels, a PNG over 50 MB, or a sixth file is refused with a short note.
3. The file lives in an owner-only folder of the cache directory; it is deleted after a successful send, when its chip is removed, at sign-out, and at start when a leftover is over a day old.

### User Story 3 - Files in thread replies (Priority: P1)
1. The thread reply box has its own **Attach** and chips; **Send** uploads, then posts the reply with `root_id` and `file_ids`; text may be empty.
2. On failure, text and files return to that reply box; if the thread was closed they wait with the thread's draft (`thread_attach`).
3. One file send at a time across channel and thread (`uploading`); a command cannot carry files.

## Requirements
- **FR-001**: The picker is `rfd::FileDialog::pick_files` on a spawned thread; the answer comes back over a channel (`attach::Done`) tagged with the destination (channel id or thread root); that channel ends with the session, so a late answer reaches nobody.
- **FR-002**: The pasted image arrives as egui's `Event::PasteImage` (egui-winit reads the clipboard; no direct clipboard dependency). Pixel count is checked before anything is converted; conversion and PNG encoding run on their own thread.
- **FR-003**: Dropping, picking and pasting share `attach::add`; only files in the paste folder are ever deleted by the app.
- **FR-004**: New dependency: `rfd` 0.18 (MIT) and, on macOS, `objc2-uniform-type-identifiers` 0.3 (MIT OR Apache-2.0 OR Zlib). No `unsafe` in the app crate.

- **FR-005**: Symlinks are refused (`symlink_metadata`); the name uploaded is `clean_name` of the file name. The picker thread always answers (panics are caught); sign-out resets the open-picker count.

## Out of scope
Upload progress, a native save-as dialog for received files (`mtl-5tq`, left for later), pasting a file copied in Finder (egui gives only text and pictures), drag and drop onto the thread box specifically.
