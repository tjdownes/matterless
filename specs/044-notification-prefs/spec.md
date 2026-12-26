# Feature Specification: Notification preferences that match Mattermost

**Feature Branch**: `worktree-agent-ab6d1e4b4f709c67e` (beads mtl-b20 part, mtl-lnz)
**Status**: Implemented and unit-tested. A channel's level, mute and "Ignore @channel" from the dialog run against the test server (docs/testing.md).

## User Scenarios & Testing

1. I right-click a channel and choose "Notification preferences...": a dialog offers desktop level, unread marks, and ignoring @channel/@here/@all. Save sends them to the server; a refusal undoes them and shows the reason.
2. A message that contains one of my keywords, my first name (if enabled) or @channel (if enabled) raises a desktop notification and the mention badge as it does in the official client; a channel set to "Nothing" stays silent, one set to "All" notifies for everything.

## Requirements

- **FR-001**: Per-channel settings are `desktop` (default|all|mention|none), `mark_unread` (all|mention), `ignore_channel_mentions` (default|on|off), read from the channel members (`GET /users/me/teams/{team}/channels/members`) and written with `PUT /channels/{id}/members/me/notify_props`. Other props (push) are untouched.
- **FR-002**: Mute (`mark_unread: mention`, `favorites.rs`) is the same setting: the sidebar's mute set is the single source for `mark_unread`; the dialog changes it through the same code. A muted channel never sends a desktop notification, whatever its own level (as the web app).
- **FR-003**: `notify::decide(post, channel props, prefs) -> Verdict {desktop, unread, mention}` is pure. Order: my own posts do nothing; channel desktop level, else my global level (`all|mention|none`, absent = all, as the web app); direct and group messages are mentions; otherwise the `mentions` list of the `posted` event decides, and with collapsed reply threads its `followers` list (level `all`: only followed threads; level `mention`: followed threads too). The app matches text itself (`@username`, first name, `mention_keys`, `@channel|@all|@here`) only for a group message whose own level is `mention`, because the server lists everyone there. A `silent_notification` post never notifies; with `force_notification` too it is an ordinary message (`PostProps::silent`), and no post gets past my settings.
- **FR-004**: Hostile input: at most 50 keywords of at most 64 characters, characters limited to letters, digits and `_-@.`; anything else cannot match and is dropped; only the first 20 000 characters of a message are scanned, in one pass with a hash lookup; props of odd type mean the default; a props object over 100 entries is ignored.
- **FR-005**: Keywords are compiled into `Prefs` when my user arrives (sign-in) or my profile is saved, never per frame.
- **FR-007**: The dialog is a modal for every guard (`notif_modal()`), refuses to open over another window, closes only by Close or Esc, keeps edits while a save is in flight (Save disabled), fetches `GET /channels/{id}/members/me` for a channel with unknown settings, and Save sends only keys that differ from the values it opened with (`ChannelProps::diff`). Combining marks count as word characters (Thai, Devanagari, decomposed accents).
- **FR-006**: Saves run on their own thread with their own result event (`Evt::NotifyResult`), share the channel's `mute:<id>` busy key (a refresh or a mute click cannot overwrite a save in flight), and are dropped with a session that ended.

## Out of scope

Push settings, "only when away", @here being online-only, thread-level (collapsed reply threads) notification settings.
