# Changelog

All notable changes. Newest first. Update this in every commit that changes behavior.

## Unreleased

### Added (keychain off switch, development session file)
- `MATTERLESS_NO_KEYCHAIN=1` makes the app never read, write or delete keychain items; the "Stay signed in" box is then disabled (and unticked) with an explanation, and the settings never claim a stay-signed-in that nothing honours.
- `MATTERLESS_TOKEN_FILE=1` (development only): keeps the sign-in in an owner-only `session.json` instead of the keychain, so rebuilt development binaries are never prompted about. Off by default; not switchable from the UI.

### Added (formatted messages)
- Markdown (bold, italic, code, lists, quotes, headings, links) and `:emoji:` shortcodes; line breaks kept. Only http(s) links can be opened; images show as links and are never fetched. Messages far off screen are not laid out, so long channels stay responsive.

### Changed (system certificate trust)
- Requests and the live connection now trust the operating system's certificate store instead of a built-in list, so servers with a company certificate authority work. Certificate errors are never ignored.

### Added (token login)
- Sign in with a personal access token for accounts that cannot use a password (SSO). The token is kept in the keychain with Stay signed in, is never revoked by Sign out, and the login screen remembers which mode you used.

### Added (history paging)
- "Load earlier messages" button: pages back through a channel 60 messages at a time; loaded history is not trimmed away by new messages.

### Added (notifications)
- Desktop notifications for direct messages and mentions (not for the channel you are looking at, never for your own messages, at most one per channel every 3 s); Alerts on/off toggle in the sidebar footer, saved in the settings; unread mention count in the window title.

### Added (thread panel)
- Thread panel: "N replies" chips, a Reply button on hover, a right-hand panel with the thread and a reply box; replies arrive live and counts are not double-counted.
- Replies are listed in their thread instead of the channel (orphaned replies stay visible).
- The thread panel refreshes after a reconnect, keeps unsent replies per thread, shows load errors, and keeps its reply box in place however long the reply grows. The window now has a minimum size.

### Added (offline banner)
- An amber banner appears when the live connection is down and clears when it is back.

### Security and reliability (from the hostile review)
- Server address is parsed and validated: https only (http for localhost), no embedded login, query or fragment; redirects are not followed.
- 30-second timeout on every request.
- The live connection detects silent death (ping and a 90 s limit), reconnects, and refreshes channels, unread counts and the open channel.
- A second login or sign-out stops the previous session's connection; events from a signed-out or other-team session are ignored.
- A failed send puts your text back in the box; sent messages appear even if the live connection is down.
- Unread counts are rebuilt from the server, ignore other teams' channels, and match `@name` as a whole word.
- Saved settings are written atomically and owner-only; keychain and settings errors are shown instead of swallowed; logging in to another server clears the old saved sign-in.
- User names are looked up in one batched request; a failed lookup is retried later instead of showing "(unknown)" forever.
- Unsent text is kept per channel, and a failed send returns to the channel it was written in.
- Live posts are merged with the loaded history instead of being overwritten; a post for a channel you did not have (a new DM, a channel you were added to) reloads the channel list.
- System notices (joins, leaves, renames) are hidden and not counted as unread; `@name` mentions ignore case and no longer match `@name.other`.
- If the server rejects the session on the live connection (401), you are signed out with a message instead of retrying forever; the connection tries every address the server name resolves to and has timeouts while connecting. A refetch after a reconnect happens only once the new connection proves to work.
- A saved session is never revoked because of a network error while resuming it.
- A saved sign-in that cannot be read from the keychain is reported instead of silently showing the login screen.
- Constitution 1.1.0: branch model (`main` production, `next` development).

### Added
- Remembered server and username, optional stay-signed-in using the OS keychain, and a Sign out button.
- Bundled Inter font.
- Unread badges and an Unreads section; marking channels read on the server.
- Quick switcher (Cmd/Ctrl+K) with people search and new direct messages.
- Shift+Enter for a new line in the message box.
- Main window following the design: team rail, sidebar, message pane with day dividers and grouped posts.
- Sign-in with MFA; channels, history, live updates over WebSocket, sending.
- Project process: Spec Kit constitution, beads backlog, README and help.
