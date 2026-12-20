# Feature Specification: Autocomplete in the message box

**Feature Branch**: `feat/autocomplete` (bead `mtl-7ct`)
**Status**: Implemented for `@name` and `:emoji:` in the channel box; `~channel`, slash commands, the thread reply box and server search came with specs 033 and 057.

## User Scenarios & Testing

### User Story 1 - Finish a mention or emoji (Priority: P1)

Typing `@al` or `:smi` at the start of a word shows up to 8 suggestions above the message box. Up/Down move, Tab or Enter insert, Esc closes, a click inserts.

**Acceptance Scenarios**:
1. **Given** I type `@` and letters, **Then** matching people I have seen in this session (plus @channel, @all, @here) are listed, prefix matches first.
2. **Given** I type `:` and at least two letters, **Then** matching emoji (with the emoji drawn) are listed; choosing one inserts `:name: `.
3. **Given** suggestions are open, **Then** Enter inserts the highlighted one instead of sending; with none open Enter sends as before.
4. `12:30`, `name@host`, a single letter after `:` or a `:` inside a word do not trigger it.
5. Esc closes the list and it stays closed for that word.

## Requirements

- **FR-001**: The word logic (`complete.rs`) is pure and works on characters, not bytes.
- **FR-002**: The list is rebuilt only when the word changes (the emoji list is large).
- **FR-003**: Suggestions are plain text inserted into the message; nothing is fetched or executed.
- **FR-004**: Modals, other focus and channel switches close the list.

## Out of scope

Skin tones. (Channel and command completion, people not yet seen, and the thread reply box: see specs 033 and 057.)
