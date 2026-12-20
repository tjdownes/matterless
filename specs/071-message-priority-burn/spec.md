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
- Burn-on-read posts: the author sees the text with a `BURN ON READ` tag (a tombstone if the server blanked it). A reader sees "Click to reveal" until they open it here; opening calls `reveal`, and the time left is the server's `expire_at` minus the server's own clock (the `Date` header of the answer; if it is missing, the configured duration), never more than `BurnOnReadDurationSeconds`, kept as a local monotonic deadline (`App::burns`). The text shows with `BURN ON READ · 7:19 LEFT` (repaints about once a second, and exactly at the deadline) and **Burn now**. At the deadline, on Burn now, or on a `post_burned` event the post is dropped from every list and cache (channel, thread, Pinned, Saved, prepared Markdown) and "Message burned" is announced to screen readers. A post that was opened before (earlier session, another device) comes back as "Click to reveal": the computer's clock is never trusted to decide whether text may show; opening it again is harmless on the server.
- A burn-on-read post has no reaction, reply, save, pin or edit tool; "Copy text" only for the author. Its text is never used by notifications ("New burn-on-read message"), screen-reader announcements, search rows, the delete confirmation, the Saved and Pinned windows (a tombstone "Burn-on-read message") or the Saved filter. Live burn posts from others are stored without text or files (`on_posted`). Notification rules (mentions, DND, muted) run on the empty text, so only channel and notification settings decide.
- One request per post at a time for Acknowledge, Reveal and Burn now (`App::act_busy`, freed by `Evt::ActDone`). A failed send puts its settings back (`in_flight_opts`, parked per channel in `parked_opts` when the user has moved on), so a burn message is never quietly sent as a plain one. Sign-out clears capabilities and all of this state.
- Capabilities are read once per sign-in (`Evt::Caps`).

## Unverified API assumptions (made from the server source and docs; nothing was sent to the owner's server)
- `GET /posts/{id}/reveal` answers with the full post JSON including `metadata.expire_at` (documented only as "post revealed"), and a standard `Date` header.
- `DELETE /posts/{id}/burn` for a reader expires it for them and returns 200; for the author it deletes it for everyone.
- `post_burned` carries `data.post_id` and is sent to the user it burned for.
- A reader's copy before reveal has an empty `message` and no `metadata.expire_at`.
- The create body for a burn-on-read post is the normal body with `type: "burn_on_read"` (priority is not combined with it by the web client as far as observed).

## Known limits
- Not tested against a live server (the owner's server was only read, nothing sent). The reveal/burn wording and look are ours.
- A server without the Enterprise Advanced licence refuses burn posts; the server's message shows in the status bar and the settings come back.
- `PersistentNotificationMaxCount` / `MaxRecipients` are not enforced client side (the server answers with an error).
- `post_revealed` (the author's recipient count) is ignored.
- An edit event never lowers a post's `expire_at`; `expire_at` itself is only used once, at opening, to compute the local deadline.
