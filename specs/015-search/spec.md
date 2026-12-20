# Feature Specification: Message search

**Feature Branch**: `feat/search` (bead `mtl-93w`)
**Status**: Implemented (channel and date filters rely on the server's own search syntax)

## User Scenarios & Testing

### User Story 1 - Find a message (Priority: P1)

Ctrl/Cmd+Shift+F opens a search window. I type words and press Enter; matching messages from this team's channels I belong to are listed newest first with channel, author, time and the start of the text. Clicking a result opens its channel.

**Acceptance Scenarios**:
1. **Given** the window, **When** I press Enter with text, **Then** "Searching…" shows, then up to 50 results, "No messages found", or the server's reason for failing.
2. **Given** results, **When** I click one, **Then** the window closes and that channel opens.
3. **Given** the server understands `from:`, `in:`, `on:`, `before:`, `after:`, "quotes" and `-word`, **Then** they work because the terms are sent as typed.
4. **Given** I search again before the answer arrives, **Then** only the newest answer is shown.
5. Esc closes the window; switching team or signing out closes it.

## Requirements

- **FR-001**: `POST /teams/{team}/posts/search` with `terms`, `is_or_search: false`, `per_page: 50`; ids are checked with `safe_id`.
- **FR-002**: Answers for a team or terms other than the current ones are dropped; Enter repeats a search unless that same search is still in flight. Result order is the server's (newest first); posts the server listed but did not send are skipped; at most 50 are kept.
- **FR-003**: Message text, names and errors in results are shown as plain text with control and bidi characters removed (`clean_to`), one line, 160 characters (never rendered as markdown or loaded as images). Rows are prepared once when the answer arrives.
- **FR-004**: The window is a modal: it blocks composer keys like the switcher and picker, and Ctrl/Cmd+K does not open on top of it.

## Out of scope

Jumping to the exact message in the channel (needs loading history around a post: separate bead), search for files, highlighting the match, paging beyond 50, searching other teams.
