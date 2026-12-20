# Feature Specification: Paste files

**Feature Branch**: `feat/paste-files`
**Status**: Implemented; the path filter is unit-tested, a real Finder paste has not been tried.

## User Scenarios & Testing
1. **Given** files copied in Finder (also Explorer), **When** Cmd+V in a message box (or with no focus), **Then** they are attached like dropped files and the file name text is not pasted. Files win over text.
2. **Given** a folder, link, huge file or more than 5 files, **Then** `attach::add` refuses it with its usual note.
3. **Given** a modal is open or another field has focus, **Then** nothing changes.

## Requirements
- **FR-001** Only on an `Event::Paste` the clipboard is read (`arboard` `file_list`, macOS and Windows only); absolute paths only, at most `MAX_ATTACH + 1` before the disk is touched.
- **FR-002** The paste event is removed for that frame; the files go through the same `Done` channel as the picker (box that has focus: thread or channel).

## Out of scope
Linux; a clipboard with files but no text event.
