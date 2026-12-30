# Parity matrix: everyday client, Mattermost web app vs matterless

Companion to `spec.md`; same format as `specs/069-left-panel-parity/parity-matrix.md` and `specs/060-admin-console/parity-matrix.md`. Rule: **parity except plugins and enterprise**.

- **Status**: `have`, `partial`, `missing`, `out` (plugin, enterprise, mobile-only, or not in the web app). The first word of the Status cell is the status; the rest is a note.
- **Endpoint**: all paths are `docs` (the public REST API reference and product knowledge), **not tested** against a server and not seen in a network log. Relative to `/api/v4`. `WS` = a WebSocket event or action.
- **Perm**: server permission that gates it (Mattermost names). "member" = being in the channel.
- **Phase**: P1 first, P2, P3. Equal to the bead's priority. Empty on `have` and `out`.
- **Evidence / Bead**: for `have` and `partial`, the spec folder, `docs/help.md` section or `src/` file the status was read from; for `missing` and `partial`, the bead (`mtl-...`) that tracks the gap. Several old beads are still open although the work is built (`mtl-2no`, `mtl-mib`, `mtl-i46`, `mtl-bvu`, `mtl-b20`); they are cited only as specs, never as gaps.
- Areas already covered elsewhere are linked, not repeated: search `specs/047-search-parity`, settings `specs/059-settings-parity`, left panel `specs/069-left-panel-parity`, admin console `specs/060-admin-console`.
- Statuses come from reading the code and docs (grep for the symbol, then the help text). Nothing was run against a server in this pass, and nothing was checked by eye in the app.

## 1. Message composer

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Formatting bar: bold, italic, strike, heading, link, code, code block, quote, lists | have | | | | spec 062; help.md "The message box" |
| Markdown preview | have | | | | spec 062 |
| Formatting keyboard shortcuts (Cmd+B, Cmd+I, and others) | have | | | | spec 062; help.md |
| Emoji picker (categories, search, recent, custom) | have; server-tested | `GET /emoji`, `GET /users/me/preferences` (recent_emojis) | | | spec 041, 037; `src/emoji.rs`, `src/picker.rs` |
| Emoji autocomplete `:na` | have | | | | spec 017, 057; `src/complete.rs` |
| Skin-tone choice for emoji | have; server-tested | `PUT /users/me/preferences` (emoji, emoji_skintone) | | | help.md "Emoji names"; `mtl-g8am` |
| `@user`, `@channel`, `@all`, `@here` autocomplete | have; server-tested | `POST /users/autocomplete`, `GET /users/search` | member | | spec 017, 057; help.md "Autocomplete" |
| `~channel` autocomplete | have | `GET /teams/{t}/channels/autocomplete` | | | spec 057; `src/complete.rs` |
| User group mentions `@group` | out | | | | enterprise (user groups) |
| Confirm before @all/@channel/@here in a big channel | have; server-tested | `GET /channels/{c}/stats` | member | | help.md "Before notifying a whole channel"; `mtl-8x9x` |
| Slash commands: list, autocomplete, run, ephemeral answer | have; server-tested | `GET /teams/{t}/commands`, `POST /commands/execute` | | | spec 033; `src/commands.rs` |
| Slash commands that open a dialog (integrations) | have (every field kind but text previews); server-tested | `POST /actions/dialogs/submit`, `lookup`, `execute`, `WS open_dialog` | | P3 | `mtl-511m`, `mtl-hqwa`; `src/interact.rs`, `src/forms.rs` |
| Scheduled posts (schedule, weekly repeat, list, edit, delete, send now) | have; server-tested | `POST /posts/schedule`, `GET /posts/scheduled/team/{t}`, `PUT/DELETE /posts/schedule/{id}` | create_post | P2 | `mtl-9zd`, `mtl-1dl1` |
| Drafts kept locally (channel and thread), restored after restart | have; server-tested | | | | spec 049; help.md "Drafts"; `src/drafts.rs` |
| Drafts synced with the server (other devices) | partial; server-tested | `POST /drafts`, `GET /users/{u}/teams/{t}/drafts`, `DELETE /users/{u}/channels/{c}/drafts[/{root}]`, `WS draft_*` | `AllowSyncedDrafts` | P3 | spec 074; text, priority and files (not files alone: the server keeps no draft without text), at most 4 MiB of draft text held; `src/draftsync.rs` |
| File upload: picker, drop, upload at once, progress, retry, limits | have; server-tested | `POST /files` | upload_file | | spec 016, 058; help.md "Sending files" |
| Paste a picture from the clipboard | have | `POST /files` | upload_file | | spec 064; `src/attach.rs` |
| Paste files copied in Finder (macOS) | have | | | | spec 064; help.md "Sending files" |
| Edit own message (Up in empty box, menu, Esc cancels) | have; server-tested | `PUT /posts/{p}/patch` | edit_post | | spec 012; help.md |
| Delete own message (confirm) | have; server-tested | `DELETE /posts/{p}` | delete_post | | spec 012 |
| Edit or delete other people's messages | have; server-tested | same, with `*_others_posts` | edit_others_posts, delete_others_posts | P3 | `mtl-fo2h` |
| Ephemeral answer to a slash command | have; server-tested | `POST /commands/execute` (response_type ephemeral) | | | `src/commands.rs`; help.md "Slash commands" |
| Ephemeral posts pushed by the server (bots, hints) | have; server-tested | `WS ephemeral_message` | | | shown above the message box; help.md "Slash commands" |
| Message priority and acknowledgement (set) | have; server-tested | `POST /posts` (metadata.priority) | | | spec 071; `src/priority.rs` |
| Burn-on-read (set) | have; server-tested | `POST /posts` (type burn_on_read) | | | spec 071 |
| Typing indicator, channel (send and show) | have; server-tested | `WS user_typing` | | | spec 019; help.md "Typing indicators" |
| Typing indicator, thread reply box | have; server-tested | `WS user_typing` with parent_id | | | help.md "Typing indicators"; `mtl-8v4i` |
| Up arrow edits the last message | have | | | | help.md "Keyboard shortcuts" |
| Ctrl+Up/Down recalls earlier sent texts | have | client side | | | help.md "Keyboard shortcuts"; `src/recall.rs` |
| Send with Enter or Ctrl+Enter | have; server-tested | preference `send_on_ctrl_enter` | | | spec 059 |
| Spell check in the box | have | client side (the computer's checker) | | | help.md "Spell check"; `src/spell.rs` |

## 2. Message list

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Reactions: add, remove, counts, who reacted, live | have; server-tested | `POST /reactions`, `DELETE /users/{u}/posts/{p}/reactions/{e}` | add_reaction, remove_reaction | | spec 013; help.md "Reactions" |
| Quick reactions in the hover bar (three most used) | have | | | | spec 026; `src/recent.rs` |
| Reply in a thread (right panel), live replies | have; server-tested | `GET /posts/{p}/thread`, `POST /posts` (root_id) | | | spec 002; help.md "Threads" |
| Collapsed reply threads: Threads list, follow, unfollow, unread | have; server-tested | `GET /users/{u}/teams/{t}/threads`, `PUT .../threads/{id}/following` | | | spec 035; `src/threads.rs` (details in section 4) |
| Collapsed reply threads: replies hidden from the channel list | have; server-tested | `GET /channels/{c}/posts?collapsedThreads=true` | | | spec 035; help.md "Threads"; `mtl-de2`; follows my preference live (`mtl-cofo`) |
| Pin and unpin | have; server-tested | `POST /posts/{p}/pin`, `/unpin` | manage_public/private_channel_properties | | spec 025; `src/api.rs` |
| Save (flag) and unsave | have; server-tested | `PUT /users/{u}/preferences` (flagged_post) | | | spec 025, 066 |
| Mark as unread | have; server-tested | `POST /users/{u}/posts/{p}/set_unread` | | | spec 028; help.md "Unread messages" |
| Copy link and copy text | have | | | | spec 030, 026 |
| Open a permalink in the same team | have; server-tested | `GET /posts/{p}`, `GET /channels/{c}/posts?before` | | | spec 030; help.md "Links to messages" |
| Open a permalink to another team or an unjoined public channel | have; server-tested | `GET /posts/{p}/info`, `GET /teams/{t}/channels/name/{n}`, `POST /channels/{c}/members` | | | join is confirmed first; help.md "Links to messages" |
| Edit history (click Edited) | have; server-tested | `GET /posts/{p}/edit_history` | | P3 | `mtl-044a` |
| "(edited)" marker | have; server-tested | | | | spec 012 |
| Reminders (Remind me) | have; server-tested | `POST /users/{u}/posts/{p}/reminder` | | | help.md "Remind me"; custom time is typed |
| Forward a message | have; server-tested | `POST /posts` with a permalink | create_post | | help.md "Forward"; public source only leaves its channel; no unjoined destinations |
| Message priority label, Acknowledge, who acknowledged | have; server-tested | `POST/DELETE /users/{u}/posts/{p}/ack` | | | spec 071 |
| Burn-on-read: reveal, countdown, burn now, author view | have; server-tested | `POST /posts/{p}/reveal`, `DELETE /posts/{p}/burn` | | | spec 071 |
| System messages: joined, left, added, removed, renamed, header, purpose | have; server-tested | posts of type `system_*` | | | help.md "Finding your way around"; `src/post_view.rs` (`draw_notice`); the server's text as one line, not combined ("A and B joined") |
| Date separators (Today, Yesterday, date) | have | client side | | | help.md "Finding your way around"; `settings::day_label`; channel list only (not the thread panel) |
| Unread line "New messages" and Jump to latest | have; server-tested | `GET /users/{u}/channels/{c}/...` (read state) | | | spec 028 |
| Jump to a date | out | | | | not in the web app as far as the docs show; not tested |
| Load earlier messages | have; server-tested | `GET /channels/{c}/posts?before=` | read_channel | | spec 004; help.md "Earlier messages" |
| Markdown: headings, emphasis, lists, quotes, links, rules | have | | | | spec 007, 048; `src/markdown.rs` |
| Markdown tables and task lists | have | | | | spec 048; help.md "Message formatting" |
| Code blocks with copy; syntax colours | have | | | | copy, fold, language label, colours for common languages (`src/highlight.rs`) |
| LaTeX (code block `latex`, inline) | have; server-tested | client side (server flag `EnableLatex`, `EnableInlineLatex`) | | | `src/latex.rs`, `latex-helper/`; help.md "Message formatting"; experimental, on by default (Settings > Display); run on the test server (its two settings, a formula of a real message) |
| Show more / Show less on long messages | have | | | | help.md "Message formatting" |
| Large emoji-only messages | have | | | | spec 063; `src/jumbo.rs` |
| Custom emoji inside message text (pictures) | have; server-tested | `GET /emoji/{id}/image` | | | spec 037; help.md "Custom emoji"; `src/custom_emoji.rs` |
| Emoji in text from colour font, `:name:` | have | | | | spec 011, 024 |
| `@mention` and `~channel` links, mention highlight | have | | | | spec 049; help.md "Odd links" |
| Hashtags as links that search | have; server-tested | `POST /teams/{t}/posts/search` | | | help.md |
| Images attached to a post, click to enlarge | have; server-tested | `GET /files/{f}`, `/files/{f}/preview` | | | spec 010; help.md "Attachments" |
| Pictures linked in message text (Markdown images) | have; server-tested | `GET /image?url=` | | | link plus a click-to-load picture, never fetched by itself (`markdown::image_urls`) |
| Animated GIF | have; server-tested | | | | help.md "Animated pictures" |
| Video poster and playback | have | | | | spec 014; macOS only (other systems `mtl-ff4v.1`) |
| File attachments: Save, Open | have; server-tested | `GET /files/{f}` | | | spec 054; progress and Cancel `mtl-82r` |
| Link previews (OpenGraph cards) | have; server-tested | `metadata.embeds`, `GET /image` | | | spec 036; `src/embeds.rs` |
| YouTube card and in-place player | have | | | | spec 039, 042 (macOS) |
| Permalink quote preview | have; server-tested | `metadata.embeds` (permalink) | | | spec 036 |
| Bot message attachments (coloured cards) | have; server-tested | `props.attachments` | | | `src/cards.rs` |
| Buttons and menus on bot cards | have; server-tested | `POST /posts/{p}/actions/{a}` | | P3 | `mtl-38ky`; `src/interact.rs` |
| BOT tag, overridden username and icon | have; server-tested | `props.from_webhook`, `from_bot`, `override_username`, `override_icon_url` | | | help.md; emoji icons not drawn; `src/botpost.rs` |
| Hostile text cleaning, link-target warning | have | | | | spec 049; `src/linkguard.rs` |
| Message bar on hover (react, save, reply, more) | have; server-tested | | | | spec 026 |
| Report a post, content flagging | out | | | | enterprise (content flagging) |
| Auto-translation | out | | | | enterprise |

## 3. Channel view

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Header bar: name, header or purpose, buttons | have; server-tested | `GET /channels/{c}`, `GET /channels/{c}/stats` | member | | Markdown popup, member count button; spec 038; help.md "Channel details" |
| Channel intro at the top ("Beginning of...") | have | client side | | | header, purpose, Add people; help.md "Channel details" |
| Details window: type, members, add and remove | have; server-tested | `GET /channels/{c}/members`, `POST/DELETE /channels/{c}/members` | manage_*_members | | spec 032; help.md "Channel details" |
| Members list beyond 200, roles shown | have | `GET /channels/{c}/members?page` | | P3 | 200 per page (up to 5000), admins and guests marked; `mtl-vwq` |
| Edit header and purpose | have; server-tested | `PUT /channels/{c}/patch` | manage_*_channel_properties | | spec 032 |
| Rename, change public/private, archive, restore | have; server-tested | `PUT /channels/{c}/patch`, `PUT .../privacy`, `DELETE /channels/{c}`, `POST .../restore` | | | spec 061, 023 |
| Convert a group message to a channel | have; server-tested | `GET /channels/{c}/common_teams`, `POST /channels/{c}/convert_to_channel` | create_private_channel, not guest | | spec 061; run against the test server |
| Channel admin role (give, remove) | have; server-tested | `PUT /channels/{c}/members/{u}/schemeRoles` | manage_channel_roles | | spec 061; run against the test server |
| Notification preferences per channel | have; server-tested | `PUT /channels/{c}/members/{u}/notify_props` | member | | spec 044; help.md "Notifications" |
| Mute a channel | have; server-tested | same (`mark_unread` mention) | | | spec 029 |
| Favorite a channel | have; server-tested | `POST .../categories` (favorites) | | | spec 029, 050; changes elsewhere show live (`preferences_changed`) |
| Pinned messages window | have; server-tested | `GET /channels/{c}/pinned` | | | spec 025 |
| Files list of the channel | have; server-tested | `POST /teams/{t}/files/search` | | | spec 054; docs/testing.md; without a search engine the server lists only the newest 100 |
| Channel bookmarks bar | have: licensed servers; standard emoji only as icons; server-tested | `GET/POST/PATCH/DELETE /channels/{c}/bookmarks`, `POST .../{id}/sort_order`, `POST /files?bookmark=true` | {add,edit,delete,order}_bookmark_{public,private}_channel; DM/GM: not a guest | P3 | `mtl-1y6` |
| Join and leave messages (show or hide) | have; server-tested | preference `advanced_settings/join_leave` | | | Settings, Display; `src/serverprefs.rs` |
| Channel banner | out | | | | enterprise |
| Browse, create, join, leave channel | have; server-tested | | | | see `specs/069-left-panel-parity` |
| Calls, huddles | out | | | | plugin (Calls) |

## 4. Threads view, mentions, saved, pinned, recent

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Threads list for the team, newest reply first | have; server-tested | `GET /users/{u}/teams/{t}/threads` | | | spec 035; `src/threads.rs` |
| Unread count pill on Threads | have; server-tested | `GET /users/{u}/teams/{t}/threads?unread=true` | | | spec 035, 069 |
| Follow, unfollow, mark all read | have; server-tested | `PUT/DELETE .../threads/{id}/following`, `PUT .../threads/read` | | | spec 035 |
| Unreads / All tabs, jump to a thread's latest reply | have; server-tested | `GET .../threads?unread=true` | | | spec 035; `src/threads.rs` |
| Thread panel: reply, close, load earlier replies | have; server-tested | `GET /posts/{p}/thread` | | | spec 002 |
| Recent mentions | have; server-tested | `POST /teams/{t}/posts/search` | | | spec 049, 069 (`mtl-yab0.15`) |
| Saved messages window, filters, unsave, undo | have; server-tested | `GET /users/{u}/posts/flagged` | | | spec 066, 025 |
| Pinned messages window | have; server-tested | `GET /channels/{c}/pinned` | | | spec 025 |
| Recent searches | have; server-tested | | | | spec 047 |
| Search and its operators | have; server-tested | | | | `specs/047-search-parity`; results of other teams and keyboard use `mtl-wdf` |

## 5. Presence and custom status

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Presence dots for DM partners, live | have; server-tested | `POST /users/status/ids`, `WS status_change` | | | spec 020 |
| Set own status: online, away, offline | have; server-tested | `PUT /users/{u}/status` | | | spec 021 |
| Do not disturb with duration, end time shown | have; server-tested | `PUT /users/{u}/status` (dnd_end_time) | | | spec 021; help.md "Presence dots" |
| Custom status: emoji, text, clear after | have; server-tested | `PUT /users/{u}/status/custom`, `DELETE` | | | spec 051; `src/custom_status.rs` |
| Custom status of others on their card | have; server-tested | `GET /users/{u}` props | | | spec 051, 034 |
| Custom status in sidebar rows and message headers | have; server-tested | `POST /users/ids` props, `user_updated` | | | the server's own emoji as pictures (`mtl-q084`); those in message headers not run against a server |
| Custom status until a date and time, recent statuses of the account | have; server-tested | `PUT /users/{u}/status/custom` (`date_and_time`), preference `custom_status` | | | `src/custom_status.rs` |
| Custom status with a custom emoji | have; server-tested | `GET /emoji/{e}/image` | | | `picture` in `src/custom_status.rs` (in the account menu its name) |
| Automatic Away after inactivity | partial (system idle on macOS, Windows, GNOME, KDE and Wayland desktops with ext-idle-notify; other Linux desktops see input in the app window only) | `WS user_update_active_status` | | P3 | help.md "Presence dots"; `src/away.rs`; `mtl-2ehs` |
| Do-not-disturb schedule | out | | | | not in the web app (durations only); not tested |
| Out of office auto-replies | out | | | | enterprise; settings part in `specs/059-settings-parity` |

## 6. Notifications

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Desktop notification for DMs and mentions | have; server-tested | `WS posted` | | | spec 003; `src/notify.rs` |
| Rules: keywords, first name, @channel, thread replies, levels | have; server-tested | `PUT /users/{u}/patch` (notify_props) | | | spec 044, 059; help.md "Notifications" |
| Per-channel notification level | have; server-tested | `PUT /channels/{c}/members/{u}/notify_props` | | | spec 044 |
| Sound | have | | | | `specs/059-settings-parity`; `src/notify.rs` |
| Click opens the channel | have: on Windows while the banner is on the screen | | | | not tried on Windows or Linux; `src/notify.rs`; `mtl-gty` |
| Dock, taskbar, launcher and title unread badge | have | | | | spec 072; `src/launcher.rs`, `src/desktop.rs` |
| Messages that arrived while offline notify | partial; server-tested | member counts after reconnect | | P3 | one summary for all teams after a dropped connection; what waited before the app started shows as unread only; specs 044, 074 |
| Live update of notification settings from other devices | have; server-tested | `WS user_updated`, `channel_member_updated` | | | `src/notifprefs.rs`; `mtl-ukk` |
| Detect blocked system notifications | partial | | | P3 | best effort hint only; `mtl-kel` |
| Tray icon, start at login | have | spec 076 | not tried on Windows or Linux | P3 | `mtl-dm6` |
| Mobile push, email notifications | out | | | | not a desktop feature (server sends them) |

## 7. Profile and account

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Profile card (from mention, author, member list, DM row, switcher) | have; server-tested | `GET /users/{u}` | | | spec 034, 069; help.md "Profiles" |
| Edit own name, nickname, position | have; server-tested | `PUT /users/me/patch` | | | spec 034; help.md "Profiles" |
| Change profile picture | partial (upload built; going back to the default picture is not); server-tested | `POST /users/{u}/image`, `DELETE /users/{u}/image` | | P3 | help.md "Profiles"; `mtl-d0x` |
| Change username or email | have; server-tested | `PUT /users/me/patch` | | | help.md "Your account's security"; `src/security.rs` |
| Change password | have; server-tested | `PUT /users/{u}/password` | | | help.md "Your account's security"; `src/security.rs` |
| Multi-factor setup and removal | have; server-tested | `POST /users/{u}/mfa/generate`, `/mfa` | | | help.md "Your account's security"; `src/security.rs` |
| Active sessions, revoke | have; server-tested | `GET /users/{u}/sessions`, `POST .../sessions/revoke` | | | help.md "Your account's security"; `src/security.rs` |
| Personal access tokens: create, revoke, new secret | have; server-tested | `POST /users/{u}/tokens`, `/tokens/revoke`, `/tokens/rotate` | create_user_access_token | | help.md "Your account's security"; `src/security.rs` |
| Sign in with password and MFA code | have; server-tested | `POST /users/login` | | | spec 005; help.md "Signing in" |
| Sign in with a personal access token | have; server-tested | | | | spec 005 |
| Sign in through SSO in a browser (OAuth, SAML button) | have | `GET /oauth/{service}/login`, `/login/sso/saml`, `POST /users/login/desktop_token` | | P3 | `mtl-sgy`; `src/sso.rs`, `signin-helper/` (Linux window); not tried against a real server |
| Stay signed in (token in the OS keychain), sign out | have; server-tested | `POST /users/logout` | | | spec 008; help.md |
| Language, time zone, display settings | partial; server-tested | `PUT /users/me/preferences` | | P3 | `specs/059-settings-parity`; time zone built (`mtl-vsd`, `PUT /users/me/patch`), languages `mtl-sjr` |

## 8. Calls

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Voice and video calls, screen share, huddles | out | | | | plugin (Calls) |
| Boards, Playbooks, Copilot | out | | | | plugins |

## 9. Keyboard shortcuts

Web list from the product docs, not tested. matterless's list is in `docs/help.md` "Keyboard shortcuts" and Settings > Keyboard shortcuts.

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Quick switcher (Ctrl/Cmd+K) | have; server-tested | | | | spec 018, 023 |
| Previous and next channel (Alt+Up/Down), next unread (Alt+Shift+Up/Down) | have | | | | spec 018 |
| Browse channels, new DM, search, saved, unread filter, teams 1 to 9 | have | | | | spec 018, 053, 069 |
| Settings and the shortcuts list (Cmd+, and Cmd+/) | have | | | | spec 045 |
| Edit last message (Up) | have | | | | spec 012 |
| Recall sent texts (Ctrl+Up) | have | | | | `src/recall.rs` |
| Escape marks the channel read | have | `POST /channels/members/me/view` | | | help.md "Keyboard shortcuts" |
| Mark all read (Shift+Esc) | have; server-tested | the channel view endpoint, `PUT /users/me/teams/{t}/threads/read` | | | asks first; help.md |
| Recent mentions (Ctrl+Shift+M), upload (Ctrl+U), account settings (Ctrl+Shift+A) | have | | | | help.md |
| Reply to last message (Shift+Up), thread panel toggle (Ctrl+.), emoji picker (Ctrl+Shift+E) | have | | | | help.md |
| Focus the message box, history back and forward, react to last message, previous and next team, channel info | have | client side | | | help.md "Keyboard shortcuts"; `src/navkeys.rs`; focus is Cmd/Ctrl+L, not the web's Ctrl+Shift+L (Browse channels here) |
| Up / Down in the Threads list, Enter opens; Cmd/Ctrl+Shift+T opens it | have | | | | help.md "Keyboard shortcuts"; `src/threads.rs` |
| Customise shortcuts | out | | | | not in the web app |

## 10. Accessibility

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Names for buttons, rows, avatars (screen reader tree) | have | | | | spec 055; `src/a11y.rs` |
| New message and "Connection lost" announced | have | | | | spec 055; help.md "Accessibility" |
| Verified with VoiceOver and other readers | partial | | | P2 | written for AccessKit, not tried with a reader; `docs/a11y-checklist.md`, `mtl-0w0` |
| Keyboard-only use: Tab order, Esc closes, menus | have | | | | spec 055, i6wm dialog kit (`mtl-i6wm.1`, `.2`); initial focus, Enter default, focus kept in the window (`mtl-i6wm.4`, tested in `src/dialog.rs`) |
| Focus returns to the box after a window closes | have | | | P3 | `mtl-x2n` |
| Contrast AA in both themes (tested) | have | | | | spec 055; help.md |
| Text size (four steps) | have | | | | spec 055 |
| Reduce motion (setting) | have | | | | spec 070 |
| Follow the OS reduced-motion and text-size settings | have (text size: Windows and GNOME on Wayland; macOS offers apps none) | | | P4 | `src/osprefs.rs`; `mtl-q0k` |
| Full accessibility review | partial | | | P2 | `mtl-3ax`: names, titles, Tab, focus and contrast tested in all 92 demo scenes; a reader and keyboard walkthrough by a person is `mtl-0w0` |

## 11. Themes

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Dark, Light, follow system | have | | | | spec 045, 059; `src/settings.rs` (`Theme`) |
| Mattermost preset themes (Denim, Sapphire, Quartz, Indigo, Onyx) and custom colours (paste a theme) | have | | | | `src/settings.rs`, `src/custom_theme.rs`; `mtl-v3dq` |
| Use the theme set in the account | have; server-tested | `GET /users/me/preferences` (theme, light_theme, dark_theme) | | P3 | `src/serverprefs.rs` (`looks`); `mtl-qwzp`; light and dark pair of newer servers `mtl-27yj` |
| Compact and standard message display | have; server-tested | preference | | | `specs/059-settings-parity` |

## 12. Teams and servers

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Several teams: rail, badges, switch, Cmd+1 to 9, last channel per team | have; server-tested | `GET /users/me/teams`, `/teams/unread` | | | spec 053; `specs/069-left-panel-parity` |
| Create, join, leave, invite, settings, members | have; server-tested | | | | spec 053; `specs/069-left-panel-parity` |
| Live team events | have; server-tested | `WS added_to_team`, `leave_team`, `update_team` | | | spec 053 |
| Drag to reorder teams | have; server-tested | `PUT /users/{u}/preferences` (teams_order) | | P3 | `mtl-vvrt`, `mtl-7dd` |
| Several servers at once | partial; server-tested | Add, switch, rename, remove; live unread, mentions, notifications and app badge from the others. One on screen at a time (spec 077); the live connections were run against the test server (docs/testing.md), as one server under two names | | P3 | `mtl-l5zh` |

## 13. Deep links

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| `https://server/team/pl/{id}` and channel links open in the app | have; server-tested | | | | spec 030; help.md "Links to messages" |
| `mattermost://` links (macOS, Windows, Linux) | have | | | | spec 031, 072; `src/extlink.rs`, `src/instance.rs`; Windows and Linux written, not run |
| `/team/messages/@user` direct-message links | have; server-tested | `GET /users/username/{name}` | | | `src/permalink.rs`; no conversation yet: opens the card |
| Link to another team or unjoined channel: switch or join | have; server-tested | | | | `src/permalink.rs`; `~channel` links of unjoined public channels ask before joining |

## 14. File preview

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Picture viewer (larger view, Save) | have; server-tested | | | | spec 010, 054; close button `mtl-i6wm.2` |
| Next and previous picture in a post | have | `GET /files/{f}/preview` | | | help.md "Attachments and pictures"; `src/preview.rs` |
| PDF, text, code and audio preview inside the app | partial; server-tested | `GET /files/{f}` | | P3 | text and code (`src/preview.rs`); PDF pages (`src/pdf.rs`, `pdf-helper/`) with zoom, search and copying text (`mtl-8tmb`), macOS and Linux (Windows: no sandbox yet); audio in the player, macOS only (other systems `mtl-ff4v.1`); `mtl-d0td` |
| Copy public link | have; server-tested | `GET /files/{f}/link` | | | help.md "Saving and opening files"; server setting `EnablePublicLink` |
| Native save-as dialog | have | | | P3 | `mtl-5tq` |
| Files of a channel, search | have; server-tested | `POST /teams/{t}/files/search` | | | spec 054, 078; the search box also sends its words to the server (one word prefix run against the test server) |

## 15. Performance and offline behaviour

| Feature | Status | Endpoint(s) | Perm | Phase | Evidence / Bead |
|---|---|---|---|---|---|
| Measured frame cost, row height cache, no repaint when idle | have | | | | README "Fast by design"; `src/perfbench.rs`, `src/rowcache.rs`; `docs/audits` |
| Paged history, bounded memory (posts, pictures, rows) | have | | | | spec 004; help.md "Earlier messages" |
| Reconnect with a "Connection lost" banner and resync | have; server-tested | | | | spec 001; help.md "The connection banner" |
| Reconnect back-off with jitter, 429 Retry-After | have | | | | spec 001; help.md "The connection banner" (`mtl-7m9`) |
| Live connection through a web proxy | have: environment proxy only, no SOCKS or system settings | `WS /websocket` over HTTP `CONNECT` | | | help.md "Web proxy"; `src/wsproxy.rs` (`mtl-227`) |
| Sidebar cost with thousands of channels | have | | | | rows sorted only on change, 0.28 to 0.30 ms at 3500 channels (`mtl-n1ts`); `src/sidebar.rs` |
| Optimistic send, Retry or Delete on a failed post; message cache for reading offline | have; sending server-tested | `POST /posts` (pending_post_id) | | | pending row, Retry, Delete (help.md "Writing"); the cache is off by default and encrypted (spec 079) |

## Summary

Counts are rows with a status other than `out`. Score = (have + half of partial) / in scope. `tools/check-docs.sh` recounts the total.

| Area | have | partial | missing | out | In scope | Score |
|---|---|---|---|---|---|---|
| 1. Message composer | 29 | 1 | 0 | 1 | 30 | 98% |
| 2. Message list | 44 | 0 | 0 | 3 | 44 | 100% |
| 3. Channel view | 16 | 0 | 0 | 2 | 16 | 100% |
| 4. Threads view, mentions, saved, pinned, recent | 10 | 0 | 0 | 0 | 10 | 100% |
| 5. Presence and custom status | 8 | 1 | 0 | 2 | 9 | 94% |
| 6. Notifications | 8 | 2 | 0 | 1 | 10 | 90% |
| 7. Profile and account | 11 | 2 | 0 | 0 | 13 | 92% |
| 8. Calls | 0 | 0 | 0 | 2 | 0 | n/a |
| 9. Keyboard shortcuts | 12 | 0 | 0 | 1 | 12 | 100% |
| 10. Accessibility | 8 | 2 | 0 | 0 | 10 | 90% |
| 11. Themes | 4 | 0 | 0 | 0 | 4 | 100% |
| 12. Teams and servers | 4 | 1 | 0 | 0 | 5 | 90% |
| 13. Deep links | 4 | 0 | 0 | 0 | 4 | 100% |
| 14. File preview | 5 | 1 | 0 | 0 | 6 | 92% |
| 15. Performance and offline behaviour | 7 | 0 | 0 | 0 | 7 | 100% |

**Total: 170 have, 10 partial, 0 missing, 12 out. Score 97.2% of the 180 rows in scope.**

**How reliable is this number?** Roughly plus or minus 10 points. The items are my own list of the web app's features from the product docs and memory, not a walk of a live web client, so a feature I forgot is not counted (the real score is probably lower), and rows are uneven in size (one row for the whole formatting bar, one each for MFA and sessions). `have` means the code and help text say so and a unit test or spec exists in most cases; none of it was run against a server or looked at on screen in this pass, and Windows and Linux were not run by hand. Items marked `out` are not counted. Several old beads are open although built, so bead status was not used as evidence. Redo the count after a walk of the web client, as was done for specs 060 and 069.
