# Feature Specification: Thread panel

**Feature Branch**: `feat/thread-panel` (bead `mtl-ihw`)
**Created**: 2026-12-19
**Status**: Implemented
**Design**: canvas artboard "Thread panel (v2)"

## User Scenarios & Testing

### User Story 1 - Read and answer a thread (Priority: P1)

A post with replies shows "N replies". Clicking it (or the Reply button that appears when hovering any post) opens a 380px panel on the right with the whole thread and a reply box.

**Independent Test**: open a channel with a threaded post, click "3 replies", read the thread, send a reply, see it appear in the panel; a colleague's reply appears live.

**Acceptance Scenarios**:
1. **Given** a post with replies, **When** the chip is clicked, **Then** the panel opens with the root post and its replies, oldest first.
2. **Given** an open thread, **When** a reply is sent, **Then** it appears in the panel and the chip count in the channel increases once.
3. **Given** an open thread, **When** someone else replies, **Then** it appears live in the panel.
4. **Given** a reply whose root post is not among the loaded messages, **Then** it is still shown in the channel, marked "Reply in a thread", so it is not invisible.
5. **Given** a failed reply, **Then** the text returns to the thread's reply box with the error shown.
6. Switching channel or team closes the panel.

## Requirements

- **FR-001**: Replies whose root is loaded are listed only in the thread, not in the channel list.
- **FR-002**: Reply counts never double-count the same post (REST echo plus live event).
- **FR-003**: The thread composer follows the main composer: Enter sends, Shift+Enter is a newline.

## Out of scope

Threads view across channels, "following" threads, editing/deleting posts.
