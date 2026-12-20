# 071 Message priority, acknowledgements and burn-on-read

Owner request: "the Mattermost client has an option to set message priority and another one for a burner message on the composer. We should probably include those."

## What the web client shows (read-only look at the owner's server, 2026-12-20, nothing sent or saved)
Server: Entry Edition, build 41996731193. `GET /api/v4/config/client?format=old` had `PostPriority=true`, `PostAcknowledgements=true`, `AllowPersistentNotifications=true` (guests false), `PersistentNotificationIntervalMinutes=5`, `PersistentNotificationMaxCount=6`, `PersistentNotificationMaxRecipients=5`, `EnableBurnOnRead=true`, `FeatureFlagBurnOnRead=true`, `BurnOnReadDurationSeconds=600`, `BurnOnReadMaximumTimeToLiveSeconds=604800`.

Composer toolbar, left to right: B I S H, link, code, quote, bullets, numbers, then a circled "!" (**Message priority**) and a flame (burn on read), then (right) Aa, paperclip, emoji, send.

**Message priority** popover (title "Message priority"): rows **Standard** (speech-bubble icon, checked when chosen), **Important** (blue circled "!"), **Urgent** (red triangle "!"); a separator; **Request acknowledgement** toggle ("An acknowledgement button will appear with your message"); after choosing Urgent a second toggle **Send persistent notifications** ("Recipients will be notified every 5 minutes until they acknowledge or reply"); buttons **Cancel** and **Apply**.

**Burn on read**: the flame is a plain toggle. On, a chip above the text reads **BURN ON READ (10m)** (the number is `BurnOnReadDurationSeconds`); clicking the flame again turns it off. There is no menu and no per-message duration.

Not observed (it needs a message to be sent): how the chip looks after Apply, the sender's and the recipient's view of a burn-on-read post, the "click to reveal" wording. Those in matterless are our own wording.

## API (from the server source and docs, not from guessing)
Sources: Mattermost server source (`model/post.go`, `model/post_metadata.go`, `channels/api4/post.go`, `channels/app/post.go`) and docs.mattermost.com/api/reference (reveal-post, burn-post). Burn-on-read is documented as Enterprise Advanced licence, server 11.2 or later; priority and acknowledgements as Professional.
- Priority: the create body carries `metadata.priority = {priority: ""|"important"|"urgent", requested_ack: bool, persistent_notifications: bool}`. Root posts only (the server checks `root_id`).
- Acknowledge: `POST /users/{me}/posts/{post}/ack`, take back with `DELETE` of the same path. Post metadata then has `acknowledgements: [{user_id, post_id, acknowledged_at}]`. WebSocket: `post_acknowledgement_added` / `post_acknowledgement_removed`, `data.acknowledgement` is the JSON string.
- Burn-on-read: create a post with `"type": "burn_on_read"` (not a reply; no post attributes; refused in self-DMs and bot DMs, by the server). The server sets the lifetime from config. Recipients get the post with no text and no `metadata.expire_at` until they open it: `GET /posts/{id}/reveal` (not for your own post) returns the post with text and `metadata.expire_at` (when it burns for that reader). `DELETE /posts/{id}/burn`: a reader's copy expires for them, the author's deletes it for everyone (needs to be revealed first). WebSocket: `post_burned` (`data.post_id`, sent to the user it burned for), `post_revealed` and `burn_on_read_all_revealed` (to the author only; not used).
- Reactions and edits are refused on burn-on-read posts by the server.

## Design
- `src/priority.rs`: `Caps` (parsed from the client config, everything off when unreadable; acknowledgements and persistent notifications need `PostPriority`; burn needs both its setting and its feature flag), `Prio`, `SendOpts` (per channel: switching channel resets it, so an "urgent" never lands in the wrong channel), `Burn` state of a received post, pure helpers, the label `tag`, the composer chips, the two buttons and the popover.
- Composer (channel box only; a thread reply is never either): an **!** button "Message priority" (popover: Standard / Important / Urgent, Request acknowledgement, and for Urgent Send persistent notifications; changes apply at once, click outside or Esc closes: there is no Cancel/Apply) and a flame toggle "Burn on read". Chips above the text (`URGENT · ACKNOWLEDGEMENT · PERSISTENT`, `BURN ON READ (10m)`) each have an x. Both buttons are hidden when the server does not offer them. Settings are cleared on send; when the send fails they are put back (so a burn message is never quietly sent as a plain one). Drafts do not keep them.
- Posts: `IMPORTANT` (accent) / `URGENT` (red) tag above the message; with `requested_ack` an **Acknowledge** button for everyone but the author (becomes **Acknowledged**, click to take back) and "N acknowledged" with the names on hover. The acknowledgement is shown when the server confirms (no optimistic update).
- Burn-on-read posts: author sees the text with a `BURN ON READ` tag; a reader sees "Click to reveal" until opened, then the text with `BURN ON READ · 7:19 LEFT` (counts down) and **Burn now**; after `expire_at` or a `post_burned` event it is "This message has burned." / removed. Saved and Pinned windows (lean view) show the post as the server sent it.
- Capabilities are read once per sign-in (`Evt::Caps`).

## Known limits
- Not tested against a live server (the owner's server was only read, nothing sent). The reveal/burn wording and look are ours.
- A server without the Enterprise Advanced licence refuses burn posts; the server's message shows in the status bar and the settings come back.
- `PersistentNotificationMaxCount` / `MaxRecipients` are not enforced client side (the server answers with an error).
- `post_revealed` (the author's recipient count) is ignored.
- An edit event never lowers a post's `expire_at`.
