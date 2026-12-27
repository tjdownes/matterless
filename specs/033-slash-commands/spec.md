# Feature Specification: Slash commands and ~channel completion

**Feature Branch**: `feat/slash-commands` (beads `mtl-l8t`, and the `~channel` and `/command` part of `mtl-7ct`)
**Status**: Implemented (`src/commands.rs`, `src/complete.rs`); the GUI was not run against a live server by the author.

## User Scenarios & Testing

### User Story 1 - Run a command (Priority: P2)

Typing `/shrug hi` or `/away` and pressing Enter runs the command on the server (`POST /commands/execute` with `channel_id`, `team_id`, `command` and `root_id` in a thread) instead of posting the text.

**Acceptance Scenarios**:
1. A message runs as a command only when it starts with `/`, not `//`, and its first word is shaped like a trigger (`a-z0-9_-`, 64 at most, any case). Known or not, it is sent to the server (the list leaves out hidden commands and may be missing), which refuses an unknown one and the text comes back. Otherwise it is posted as text (`//x`, `/usr/bin`, ` /me`).
2. An ephemeral (or untyped) answer's `text` is shown as plain cleaned lines (12 lines, 300 characters each) in a dismissible box above the message box. `in_channel` answers are not shown: the server posts them.
3. If the server refuses, its reason is shown and the text goes back where it was typed (the `SendFailed` path). A message with attached files and a command is not sent.
4. `goto_location`: a relative path is this server's; a page the app knows (`channels/{name}`, `pl/{id}`) opens in the app (waiting for the reloaded channel list if the channel is new), another path of this server or an `https` address opens in the browser through the safe-link check; `//host`, other schemes, logins in the address are refused with a status message.
5. After `/away`, `/online`, `/dnd`, `/offline` the presence is asked again at once; after `/join`, `/leave`, `/msg`, `/groupmsg`, `/open`, `/header`, `/purpose`, `/invite`, `/kick`, `/remove`, `/rename`, `/mute` the channel list is reloaded; the reload is what drops a left channel.
6. A live `open_dialog` event shows the form (since beads mtl-38ky, mtl-511m and mtl-hqwa, `src/interact.rs` and `src/forms.rs`).

### User Story 2 - Complete commands and channels (Priority: P2)

`/` as the first character suggests up to 8 commands (trigger, hint, description; prefix matches first, then others containing it). `~` plus at least one letter suggests up to 6 channels of this team that I am in (public and private, by URL name or display name), inserting `~name `. Tab/Enter/Esc/arrows as for `@` and `:` (spec 017).

**Acceptance Scenarios**:
1. `/usr/bin`, `//x`, `and/or`, `a /x` do not trigger the command list; `~` follows the same word-start rule as `@`.
2. Before the server's list has arrived (or if it failed) the built-in commands are suggested without hints.

## Requirements

- **FR-001**: Server text (trigger, hint, description, answer, display names) is cleaned (`clean_to`: no control or invisible characters) and capped; the list holds at most 200 commands; a trigger that is not `[a-z0-9_-]{1,64}` is dropped.
- **FR-002**: The command list is a best-effort request on its own thread, keyed by team; an answer for another team is dropped; it is cleared on team switch and sign-out. A failure leaves the built-ins.
- **FR-003**: Running a command is on its own thread so a slow integration does not hold the worker. All ids go through `safe_id`.
- **FR-004**: No new dependency, no unsafe code.

## Out of scope

Dialogs and `trigger_id`, interactive message buttons, `ephemeral_message` live events from other devices, per-channel `autocomplete_suggestions` (argument completion), completion in the thread reply box, `~channel` for channels I am not in. Client-side commands of the web app (`/settings`, `/search`, `/shortcuts`, `/logout`) are not supported.
