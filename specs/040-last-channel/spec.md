# Feature Specification: Reopen where you were

**Feature Branch**: `feat/last-channel` (owner request)
**Status**: Implemented.

## User Scenarios & Testing

1. Quit the app in channel X of team T, start it again (saved sign-in): T and X open on their own.
2. If X is gone (left, archived) or T no longer lists me, the first team opens and its default channel (`town-square`, as Mattermost does); with none, the "Pick a channel" screen as before.
3. Switching team opens the channel last used in that team.

## Requirements

- **FR-001**: `Config` gains `last_team` and `last_channels` (team id -> channel id), `#[serde(default)]` so old files load; ids are checked with `safe_id` on load, at most 50 entries are read from the file, and once more than 50 are held only the current team's is kept.
- **FR-002**: Saved (atomically, 0600) after a channel is opened or a team selected, at most every 2 seconds and again when the app exits (no disk write per key repeat); a failed write is reported once. Only ids, never text. The ids stay in the file after sign-out (DM channel ids contain user ids: the file is owner-only).
- **FR-003**: `pick_team` / `pick_channel` are pure and tested; the restore happens once per team selection, on the first channel list, and only if no channel is open yet (so a link, command or click that got there first wins).

## Out of scope

Remembering scroll position, the open thread or unsent drafts across launches, remembering per server (the settings file holds one server).
