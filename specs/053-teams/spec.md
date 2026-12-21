# Feature Specification: Teams like the Mattermost desktop client

**Feature Branch**: `feat/teams` (bead `mtl-49k`)
**Status**: Implemented, not yet checked against a real server or by eye.

## User Scenarios & Testing

### User Story 1 - Team rail with badges (Priority: P1)
Each team is a square on the rail, in `teams_order` order (preference category `teams_order`, name "", comma-separated ids; teams not listed follow alphabetically; the preference is never written). Other teams show a mention number or an unread dot; the open team is marked; the tooltip is the full name and the count. Cmd/Ctrl+1..9 open the Nth team (not while a window is open).

**Acceptance Scenarios**:
1. `GET /users/me/teams/unread` (`[{team_id,msg_count,mention_count}]`) is read at sign-in, after a resync, every 60 s, and 5 s after a live post in a channel that is not in the open team (a cheap trigger; the post event does not carry the team).
2. Mentions beat the dot; over 99 shows `99+`; the open team shows no badge.

### User Story 2 - Join a team (Priority: P2)
**+** on the rail opens "Join a team": `GET /teams?page=&per_page=50` (at most 4 pages, 200 teams), only `allow_open_invite` and not deleted, minus teams I am in. **Join** sends `POST /teams/{id}/members` `{team_id,user_id}`, then the list is read again and the team opens. A refusal says an invitation is needed. The same window has **Invite link or code** (`teams::parse_invite`: a bare code, or a link of the connected server only, `/signup_user_complete/?id=` or `?t=` for an emailed token; all else is refused) and **Join with invite** sends `POST /teams/members/invite?invite_id=` or `?token=`; the answer's `team_id` is opened. 400/404 say the code is invalid or expired, 403 that the team limits who may join. Not checked against a real server (endpoint from memory of the Mattermost API; the server source in scratchpad has no teams code).

### User Story 3 - Leave a team (Priority: P2)
Right-click a team, **Leave team…**, confirm (states the effect); `DELETE /teams/{id}/members/{me}`. If the open team is left another opens and the status line says so; with no team left the app says to use **+**.

### User Story 4 - Live events (Priority: P2)
`added_to_team` / `restore_team` (read the list again), `leave_team` (mine) / `delete_team` (remove), `update_team` (rename in place).

## Requirements
- **FR-001**: Team names are cleaned when read (`de_name`, `clean_to`); ids pass `safe_id`; at most 200 teams, 50 per page, counts never negative, event payloads over 16 KiB ignored.
- **FR-002**: Pure logic (order, unread merge, badges, join rows, bodies, events, `apply`, `locate`) lives in `src/teams.rs` with tests.
- **FR-003**: Join and Leave windows count as modals (`chan_modal`), so every guard covers them. Worker answers go through the gated `Out`.
- **Not verified visually**: rail layout, badge placement, context menu, dialogs.
