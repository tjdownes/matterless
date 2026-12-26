# Feature Specification: Search parity with Mattermost

**Feature Branch**: `feat/search-parity` (extends spec 015)
**Status**: Implemented; layout not verified visually

## User Scenarios & Testing

### User Story 1 - Search like the web app (Priority: P1)
I type Mattermost search syntax (`from:`, `in:`, `on:`, `before:`, `after:`, `-term`, "phrase", `term*`, `#tag`); it is sent as typed and the matching words are highlighted in the results.

**Acceptance Scenarios**:
1. **Given** results, **Then** each snippet shows matches of plain words, phrases, `term*` and `#tag` highlighted, never of `-terms` or operators.
2. **Given** a full page, **When** I click "Load more", **Then** the next page (`page`, `per_page: 50`) is appended without duplicates, to at most 200.
3. **Given** I type `from:an` or `in:to`, **Then** people (server `/users/search`) or my channels are suggested; click, Tab or (after choosing with Up and Down) Enter inserts the name and a space; Enter without a choice searches.
4. **Given** `before:2026-13-01`, **Then** a hint says a date is wanted; the search is still allowed.
5. **Given** the toggle "Include other teams and archived channels", **Then** `POST /posts/search` with `include_deleted_channels: true` is used; a server that refuses shows its reason.
6. **Given** an empty box, **Then** the last 10 searches show as chips; a click runs one, "Clear" forgets them.
7. Clicking a result uses the existing `jump_to` (spec 030); a result whose channel is not in the current team's list says "another team or archived channel" and opens the same way, which switches to its team. Nothing switches before a click or Enter.
8. **Given** results, **Then** Down in the box goes to the first, Up, Down, Home and End move between them, Enter opens, and a screen reader hears each as one button and the number found.

## Requirements
- **FR-001**: `src/searchq.rs` holds the pure logic: `parse`, `problem`, `request_body`, `completing`/`apply`, `terms`/`highlight`, `push_recent`/`clean_recent`. All with unit tests (emoji, combining marks, `İ`).
- **FR-002**: Highlight ranges are byte ranges on character boundaries of the already cleaned text; case folding runs on folded characters and a match that would end inside one original character is refused. Drawing re-checks boundaries.
- **FR-003**: Hostile data: results capped at 200 (pages of 50, `page` clamped), query capped at 256 characters, at most 12 highlight terms and 64 ranges, suggestion values restricted to `[A-Za-z0-9._-]` so a name cannot add words to the query.
- **FR-004**: Recent searches live in `Config.recent_searches` (`#[serde(default)]`, cleaned on load: control characters dropped, 256 characters, no duplicates, 10 entries). Stored in plain text in the config file, only while drafts are kept (**Keep drafts between runs** on and **Stay signed in** on; otherwise they live in memory only), and only for the server and user that typed them (`recent_owner`, claimed in `Evt::Session`/`Evt::Me` once both are known; for anyone else the list is emptied). Sign-out clears them.

**Known (release review, deferred):** the config file is still written from the UI thread (without fsync), and findings 10 and 11 of the second review were skipped on purpose.
- **FR-005**: The search runs on its own thread with its own result event, gated per session; an answer is taken only for the same team, terms, scope and page.
- Modal guards are unchanged (the window was already listed everywhere).

## Out of scope
Date picker, file search, opening a message of an archived channel.
