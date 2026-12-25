# Spec 074: Synced drafts and missed-message notification

Beads `mtl-otu`, `mtl-7ie`. Scheduled messages (the other half of `mtl-otu`) were built earlier.

## Server
`AllowSyncedDrafts` (client config) and the account preference `advanced_settings.sync_drafts`. `POST /drafts` (empty text deletes without an event, so deletes use `DELETE /users/me/channels/{c}/drafts[/{root}]`), `GET /users/me/teams/{t}/drafts` (`null` when none), events `draft_created`, `draft_updated`, `draft_deleted`. Writes carry `Connection-Id` (from the `hello` event) so they are not echoed back.

## Rules
- Nothing is written before the team's drafts were read; one write per draft at a time.
- Changed on one side: it travels. Changed on both: a three-way merge (`src/merge3.rs`) from the last version both knew, by lines and then by words. A clash keeps both versions of the line, one under the other, in an order that does not depend on the device, so both end with the same text. Start not known (after a restart only its hash is): lines that both have are kept once.
- Versions are ordered by the server's `update_at`, never by a local clock. An older version that arrives late changes nothing, unless a write of mine replaced it unseen: then it is merged.
- A version stored within 60 s of a write of mine that lacks a word, sign or file of it was written without knowing it, as far as anyone can tell, and is merged from the version before. One that has them all is taken as it is: nothing can be lost, and two devices never write in turns for ever. After 60 s what is missing was taken out here too, and can be restored (next rule).
- **Typed text is never lost without a way back.** The app notes the box text as last typed here (`own`). When a version from elsewhere, or a deletion, takes a word of it out of the box, the text from before is kept, one per draft (`kept`; a second loss is merged into it), with a line and **Restore** / **Dismiss** above the box. Restore puts it back, or merges it when the box has changed since. It is saved with the drafts (same switch, same limits, same sign-out), never sent to the server, never taken from or saved for a box that burns, and ends when the draft is sent (also from another device, if the message has all its words), scheduled, deleted, restored or dismissed. No room for it (256 KiB): the box is left as it is. On the disk it is cut at 16,000 characters, like every draft. After a restart `own` is not known, so the whole box counts as typed here.
- A merge never ends empty when one side has text, and never deletes the draft on the server; only sending, emptying the box or burn-on-read does. Its result is checked: if a word one side added is not in it, or the texts are too long to compare (a fixed number of steps for the whole merge), both texts are kept whole.
- A deletion within 2 s of my write leaves my text.
- A plain draft made burn-on-read elsewhere: an unchanged copy here goes, from the box and the disk; one typed on stays and becomes burn-on-read here too, until the user switches that off. Unchanged means: all that was typed here is in the burn-on-read text. A thread reply cannot burn: it stays in the box and on this disk, is not written to the server until it is sent or emptied (`unshared`, also after a restart), and a line above the box says so.
- Nothing from elsewhere enters an open box within 2 s of the last change to its text; the cursor stays with the words around it.
- Gone on the server and unchanged here since it was in step: cleared here. `Drafts.server` keeps a hash of each server copy across restarts, and marks deletions not yet confirmed; failed deletes are retried every 30 s.
- Switching burn-on-read off reads the list again before anything is written.
- Burn-on-read text is never written; a server copy is deleted when the switch is turned on; burn-on-read drafts from elsewhere are neither shown nor overwritten; a line above the box says that one is there.
- A write that was still out at a quit, or a draft held back, is noted by its hash too: after a restart that text counts as an old one of mine, so it is deleted if the box was emptied or burns.
- Files travel by id once uploaded, and are merged three-way like the text. Only ids the server describes in `metadata.files` are taken (the others were sent or belong to somebody else).
- Missed messages: one notification per reconnect, from the member counts (no extra requests).

## Known limits
The server does not say which version a device started from, so a doubt keeps both texts and a part can come twice. A device that is cut off, or another client, and overwrites the draft more than 60 s after my last write without having seen it, takes my words out of the box here too; they can be restored on the device that typed them. Words are compared, not their order: a rearranged text is not offered. A draft of files alone is not synced (the server deletes a draft without text); files from elsewhere have no thumbnail; priority-only changes on an empty box are not kept; other teams' and app-not-running messages do not notify.
