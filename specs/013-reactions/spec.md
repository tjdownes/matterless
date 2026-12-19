# Feature Specification: Emoji reactions

**Feature Branch**: `feat/reactions` (bead `mtl-9w7`)
**Status**: Implemented (custom server emoji are a separate bead)

## User Scenarios & Testing

### User Story 1 - React to a message (Priority: P1)

Reactions appear under a message as small chips (emoji and count). Clicking a chip adds or removes your own reaction. A **React** button on hover opens a picker with common emoji and a search box. Reactions from others arrive live.

**Acceptance Scenarios**:
1. **Given** a message with reactions, **Then** one chip per emoji with its count shows, highlighted when I reacted, in the channel and in a thread.
2. **When** I click a chip, **Then** my reaction toggles at once and is confirmed by the server; if the server refuses, it is undone and the reason shown.
3. **When** I choose React and pick an emoji, **Then** it is added (picking one I already have removes it).
4. **Given** the picker, **Then** typing filters all standard emoji by name; Esc closes it.
5. **Given** someone else reacts or removes a reaction, **Then** the chips change live.
6. An emoji name the app does not know (a custom server emoji) is shown as `:name:` text, and can still be toggled.

## Requirements

- **FR-001**: Add = `POST /reactions`, remove = `DELETE /users/{me}/posts/{post}/reactions/{name}`; live updates from `reaction_added` / `reaction_removed`.
- **FR-002**: Applying a reaction change is idempotent (our request and the live echo).
- **FR-003**: Emoji names are validated (`[A-Za-z0-9_+-]`, at most 64: custom emoji may use capitals) before they reach a URL, and the path is built literally as the official client does ("+1" stays "+1"). Reactions with other names in server data are ignored.
- **FR-005**: A failed change undoes the screen only if no newer change to the same reaction is in flight, and the message is refetched so the server's state wins.
- **FR-004**: Reaction metadata that is malformed is skipped, never failing the message list.

## Out of scope

Custom server emoji images, "who reacted" lists, recent/frequent emoji, skin tones.
