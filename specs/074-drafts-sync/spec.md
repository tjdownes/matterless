# Spec 074: Synced drafts and missed-message notification

Beads `mtl-otu`, `mtl-7ie`. Scheduled messages (the other half of `mtl-otu`) were built earlier.

## Server
`AllowSyncedDrafts` (client config) and the account preference `advanced_settings.sync_drafts`. `POST /drafts` (empty text deletes without an event, so deletes use `DELETE /users/me/channels/{c}/drafts[/{root}]`), `GET /users/me/teams/{t}/drafts` (`null` when none), events `draft_created`, `draft_updated`, `draft_deleted`. Writes carry `Connection-Id` (from the `hello` event) so they are not echoed back.

## Rules
- Nothing is written before the team's drafts were read; one write per draft at a time.
- Changed on one side: it travels. Changed on both: the box holds both texts, mine first.
- Gone on the server and unchanged here since it was in step: cleared here. `Drafts.server` keeps a hash of each server copy across restarts, and marks deletions not yet confirmed; failed deletes are retried every 30 s.
- Switching burn-on-read off reads the list again before anything is written.
- Burn-on-read text is never written; a server copy is deleted when the switch is turned on; burn-on-read drafts from elsewhere are neither shown nor overwritten.
- Missed messages: one notification per reconnect, from the member counts (no extra requests).

## Known limits
No attachments; priority-only changes on an empty box are not kept; a write applied by the server but never confirmed before a quit may merge with itself; messages that arrived while the app was not running do not notify.
