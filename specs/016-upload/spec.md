# Feature Specification: Send files

**Feature Branch**: `feat/upload` (bead for file send under `mtl-w4k`'s sibling parity items)
**Status**: Implemented for channels (replies in a thread cannot carry files yet; no file picker button, no paste)

## User Scenarios & Testing

### User Story 1 - Attach files by dropping them (Priority: P1)

Dropping files on the window adds them above the message box; **Send** uploads them and posts the message with them. A file chip can be clicked to remove it.

**Acceptance Scenarios**:
1. **Given** a channel is open, **When** I drop a file, **Then** a chip with its name and size appears; dropping more adds up to 5; the same file twice is added once.
2. **When** I press Send (or Enter) with text, files, or both, **Then** the files upload one after another, then the message is posted with them; an empty message with files is allowed.
3. **Given** a folder, a file over 50 MB, or a sixth file, **Then** it is refused with a short note.
4. **Given** an upload or the post fails, **Then** the text and the files come back to the message box and the reason is shown.
5. Attachments are cleared when I switch channel or team or sign out.

## Requirements

- **FR-001**: Upload with the raw-body form `POST /files?channel_id=&filename=` (query values URL-encoded), one file per request; the id from `file_infos[0].id` is checked with `safe_id`; the post carries `file_ids`.
- **FR-002**: Size is checked before reading and again while reading (a file may grow); at most 50 MiB per file, 5 files; the whole file is held in memory while it uploads.
- **FR-003**: Only the file's last path part is sent as its name; shown names pass `clean_name`.
- **FR-004**: The upload request has a 600 s limit; a failure stops the batch and nothing is posted.

- **FR-005**: Uploads run on their own thread (the worker keeps serving everything else), one file send at a time; the composer says "Uploading…" meanwhile. On failure files (and text) return to that channel's composer, also when another channel is open then. Files already uploaded before the failure stay unattached on the server, and a retry uploads all again. Symlinks are followed (the user dropped them). A dropped file swapped for a FIFO before Send could hang that upload thread; it is not guarded (it needs local interference).

## Out of scope

A file picker button, paste from the clipboard, upload progress, uploads in thread replies, downloading/saving received files, retrying only the failed file.
