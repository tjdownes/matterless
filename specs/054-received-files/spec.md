# Feature Specification: Received files

**Feature Branch**: `feat/files`
**Status**: Implemented (not yet checked against a real server: the UI and the file search endpoint are unverified)

## User Scenarios & Testing

### User Story 1 - Save an attachment (P1)
1. **When** I click **Save** on a file line, a picture's right-click menu or the picture view, **Then** the file is written to Downloads under a safe name and a line shows the path with "Show in Finder".
2. A name that exists gets ` (1)`; an existing file or link is never replaced or followed.
3. A failed or oversized (over 100 MB) download leaves no file behind.

### User Story 2 - Open safe types (P1)
1. **When** I click **Open** on a picture, PDF, text, audio, video or Office file, it is saved to a private temporary folder and opened with the system.
2. Programs, scripts, app bundles, disk images, installers, shortcuts, HTML/SVG, macro-enabled documents and the legacy Office/OpenDocument formats show a warning and only **Save**.

### User Story 3 - Channel files (P2)
The **Files** button lists the channel's files, newest first, with thumbnail, size, uploader, date, Save/Open, Load more.

## Requirements
- **FR-001**: Downloads happen only on a click, on their own thread, streamed to a temp file (`.matterless-*.part`) in the target folder, then renamed over a name claimed with `create_new` (0644 set explicitly; never executable).
- **FR-002**: `files::safe_name`: last path part (`/` and `\`), no control/bidi/hidden characters, `:<>"|?*` become `_`, no leading or trailing dots or spaces, Windows device names get a `_` prefix, at most 120 characters and 200 bytes, extension (letters and digits, up to 16) kept, never empty.
- **FR-003**: `files::can_open` decides by the sanitised name's extension against an allow-list; the server's mime type is never consulted. `is_risky` (a block-list) only decides the warning; anything not allow-listed is not opened.
- **FR-004**: Opening uses a per-session folder (mode 0700, new each session), `open`/`explorer`/`xdg-open` with an argument array and an absolute path; the folder is deleted at sign-out and exit.
- **FR-005**: The list uses `POST /teams/{team}/files/search` with `{terms:"in:<channel name>" (only for a name of [a-z0-9._-]; otherwise only `channel_ids`, plus dropping other channels' rows client-side), channel_ids:[id], page, per_page:50}`; rows of other channels, bad ids and duplicates are dropped client-side; at most 500 rows; texts pass `clean_to`.
- **FR-006**: Saved and channel-list answers carry a session number (`files::State::life`, and a window number for the list) that moves on at sign-out and when the window opens or closes; an older answer is dropped (as well as the per-session `Out` gate). One save per file at a time, at most 4 at once; a refused click says so in the result line.

## Out of scope / known gaps
No save-as dialog (needs a new platform dependency; Downloads is used), no download progress bar (a "Saving…" line), no cancel, no drag-out, no download of files from thread replies' side panel beyond the same file lines. A crash leaves the temp folder (`matterless-open-*` in the system temp folder) behind.

- **FR-007**: The Open allow-list is `png jpg jpeg gif webp bmp tif tiff heic pdf txt md log json mp3 wav m4a aac flac ogg opus mp4 mov m4v webm mkv avi docx xlsx pptx`. Legacy binary Office/OpenDocument formats (`doc xls ppt odt ods odp`), `rtf`, `csv`, `pages` and `numbers` are Save-only; so is everything macro-enabled.
- **FR-008**: The private open folder is created non-recursively (0700) and never recreated by a save: a save into a missing folder fails (only the Downloads folder is created if missing). At startup, `matterless-open-<pid>-<nanos>` folders in the temp folder and `.matterless-<pid>-<nanos>.part` files in Downloads older than a day are removed (exact names only, never links, only if owned by the current user).
- **FR-009**: The file list shows a **Retry** button for any error, also on the first page.

## Known gaps
- **The channel file search endpoint is unverified** against a real server (request and answer shape, `in:` term, `channel_ids`).
- **No quarantine flag.** Files we write carry no `com.apple.quarantine` attribute, so a saved `.dmg`, `.app` or installer is not checked by Gatekeeper when the user later opens it from Finder. This is why such types are never opened by matterless and carry a warning. Setting the attribute needs `xattr` (a command or an unsafe call) and is not done yet.
- The download limit is a 600 s total time limit (the HTTP library has no idle timeout).

**Update (release review):** on macOS the quarantine attribute is now set after the rename in `save_file` (also for Open's temporary copy), with `/usr/bin/xattr -w com.apple.quarantine "0081;<hex time>;Matterless;" <path>` (absolute path, the file as a separate argument), best effort. The "No quarantine flag" statement above no longer holds. Programs and disk images still are never opened by matterless.
