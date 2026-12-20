# Changelog

All notable changes. Newest first. Update this in every commit that changes behavior.

## Unreleased

- **Secrets guard**: `.gitignore` blocks secret file names and keys; `tools/check-secrets.sh` (pre-commit hook and CI) refuses staged secrets; a scan of the whole history found none.

### Changed (internal)
- `main.rs` is split (beads mtl-zmt.8, .9, .10 in part): `main_ui` is a short orchestrator over per-panel methods (`ui_*.rs`, what flows between panels is one `FrameActs`), `drain` is the receive loop over per-family handlers (`drain*.rs`), and the send and burn-on-read state of `App` are two small structs (`SendState`, `BurnState`). No change in behaviour: every demo screenshot renders identically. New test: a late answer of an ended session is dropped (mtl-3pp.3).

### Release-prep fixes
- **Admin console hidden by default**: its pages are placeholders, so the account menu entry shows only after Settings > Advanced > **Show the admin console preview** is on.
- **Regenerate invite link and Restore channel work**: a POST or PUT without a body was sent as a GET; it now goes out as a POST or PUT.
- The macOS bundle build no longer embeds the build user's home path; `open` is run by absolute path; the team list is capped at 200.

### Fixes: team windows
- **Section titles keep both buttons**: on the Direct messages title the **+** no longer disappears when the pointer moves onto the **...** (the button over the title took the hover from the title). Both buttons now show while the pointer is anywhere on the title row, a button has the keyboard focus, or the menu is open (Tab from the **+** reaches the **...**); same rule for the Favorites and Channels titles (their **...**). Test: the real sidebar with the pointer on the title, on the **...** and on the **+**, in both sidebar modes.
- **Team icons are shown** (the rail showed initials only, because the app never loaded them). A team with `last_team_icon_update` above 0 has its picture fetched (`GET /teams/{id}/image`, through the avatar thread, the 1 MB cap and the avatar decoder limits: checked size, dimension limit before decoding, crop to a square, shrunk to 96 px) and drawn in the rail square (1 px border) and in Team settings > Info. A failure or a team without an icon keeps the initials (a changed icon keeps the old picture until the new one arrives); one entry per team, asked again only when the stamp changes (the `update_team` live event now carries it). The active team on the rail has a 2 px accent ring (the bar at the left is easy to miss on a picture) and a hovered one a darker border. Not in the Join team list (it has no stamp). Tests: which icons are asked, the changed-icon key and event; demo team has a generated icon.
- **Team settings, Access tab**: the Regenerate invite link button no longer lands on the footer line next to Cancel and Save. The window is taller (480), its body scrolls when the window is small, and Invite link, the button and its note are one left-aligned group. Tab into the button scrolls it into view (also for other buttons and text boxes in a scrolling body). Tests: left edges of label, button and field are equal and the group clears the footer by 8 pt; no shape of any team window (Create, Invite, Settings Info and Access, Members) crosses the footer's top edge, at two window sizes, dark and light. Screenshot scene `teamaccess`.

### Left panel: Create channel and the + menus (spec 069, beads mtl-yab0.6 and .7)
- The **Create** tab of Channels is the web app's form: Channel name, the channel's address with an **Edit** link, **Public** / **Private** radios, Purpose (250), and **Add to category** while categories are on. The web name follows the name (accents are transliterated: *Café* gives `cafe`) until edited; reserved names (`town-square`, `off-topic`), channels you already see and bad characters are refused before sending; a server "already exists" shows under the web name. Create stays off until valid, Enter in the name box creates, the name box is focused on open, and closing a filled form asks "Discard changes?". A choice you may not make is not offered (public / private creation permissions are read with my roles and my team roles; unknown means both are shown).
- New **+** button in the sidebar header (between the team name and About) with Create new channel, Browse channels, Open a direct message, Create new category (categories mode only) and Invite people (opens the team invite window); shortcut hints at the right. New **Add Channels** row at the end of the Channels section with the first three. Not tested against a live server.

### Left panel: team menu, Create a team, Invite people, Team settings, Manage members (spec 069 `.10` `.11` `.12`, mtl-wbm)
- **Team menu**: click the team name in the sidebar header (a small arrow marks it): Invite people (shown to everyone; the server's invite permission decides), Team settings and Manage members (only shown when you are a team admin or system admin; the server still decides), Create a team, Join another team and Leave team. The rail's right-click menu has Team settings (admins) and Leave team; the **+** on the rail opens Create a team / Join another team.
- **Create a team**: team name (up to 64), URL name (filled in from the name, editable; 2 to 64 lowercase letters, digits or hyphens; reserved names refused) and **Public team** (anyone on the server can join; off: by invitation); the new team opens when created, and if you closed the window first the status line says the team was created.
- **Invite people**: several addresses at once (comma, space or new line; checked, deduplicated, at most 20; more than 5 asks to confirm), and **Copy invite link** (the server may give members who cannot invite no link: the button stays off and says so). If the server cannot send email the window says so and points at the link. The invite code is never shown or logged.
- **Team settings**: Info (name, description up to 50, initials as the icon; uploading a picture is not available) and Access (Public team, allowed email domains, Regenerate invite link with a confirm that names the team; text read from the server is cleaned). Only the fields you changed are sent; closing with edits asks "Discard changes?".
- **Manage members**: members (50 per page, at most 1000 kept, only the rows in view are drawn; search for others), Make or Remove admin (`schemeRoles`) and Remove from team, each with a confirmation that names the person and the team. The only admin of a team cannot be demoted or removed (a partly loaded list warns instead). After a removal the first page is read again. A search typed while another request runs is sent when it ends. Whether you manage a team is read per sign-in; a failed read hides the entries (a system admin who is not a member still gets them).
- Tests: slugs, addresses (including hostile ones), domains, request bodies, permissions, member rows, and real-window geometry of the four windows at two sizes. Screenshot scenes `teammenu`, `createteam`, `inviteteam`, `teamsettings`, `teammembers`.
- Known limits: no team icon upload; "Join with an invite link" (mtl-bil) is still missing; whether you manage a team is read when its menu opens, so entries can appear a moment after.

### Fixes: priority button and jumping composer
- The message-priority button opens its popover again (a click did nothing: the demo's "open it" override replaced egui's own click handling). Test: a simulated click opens it, Esc closes it.
- Setting or clearing burn-on-read or a priority, and adding or removing file cards, no longer makes the message list jump: the chip row and the cards fold over 160 ms like the formatting bar (instant with Reduce motion). Test: real-window geometry for the chip row (burn and priority, set and clear, stuck to the bottom and scrolled up); the file-cards fold uses the same helper but has no geometry test of its own.

### Performance round 2 (audit 2026-12-21, beads mtl-5pye, mtl-fgry, mtl-8ztp, mtl-0v55)
- **"Load earlier messages" has a ceiling** (mtl-0v55): once 3 000 or more messages are held the button is replaced by a note ("Older messages are loaded. Open the channel again to start from the latest."). The ceiling is soft: the page that crosses it is kept (up to 3 059), and live messages and jumps to a message can add more. A long scroll-back can no longer grow to hundreds of MB.
- **An uploading attachment no longer keeps the app repainting at the display rate** (mtl-8ztp): the card's spinner is a hand-drawn arc and the card asks for a repaint every 66 ms (it was every frame, for up to 11 minutes on a stuck upload). A test checks the repaint delay.
- **No more memory growth per message drawn** (mtl-fgry): the hover bar's focus flag, the "more" menu flag, the "Show more" fold flag and every code block's copy-button flag were stored in egui's memory for each message ever drawn and never freed (about 700 entries per 500-message channel; 141 000 entries and +58 MB after 200 channels). They are now stored only while true. A test draws 500 messages in each of 3 channels and checks the entries stay flat. A code block's scroll area and text box still keep one small egui entry each per block viewed.
- **A channel or thread opens without laying out every loaded message** (mtl-5pye): rows nobody has measured yet get an estimated height (from their text, attachments and whether they open a group, scaled by what rows of the same kind measured in this channel) and only the rows near the view are drawn, starting from the newest at the bottom. First frame of a channel (release build, same machine, before to after): 500 posts 30 to 7.5 ms, 2 000 posts 64 to 4.7 ms, 10 000 posts 299 to 6.8 ms; a thread of 1 000 replies 27 to 2.3 ms. The scroll bar length is approximate until rows are visited.
- **Scrolling up through never-measured messages does not make the view jump** (mtl-5pye): when a row above the view gets its real height, the difference is taken out of the space in front of the first visible row in the same frame and the scroll offset follows in the next, so nothing on screen moves (a test scrolls through 500 mixed posts: a visible row moved at most 1 point from its steady pace; without the correction up to 250). A channel that opens at its unread line keeps scrolling to it, one frame at a time with the list hidden, until the line is at the top (about 8 frames), because the rows measured on the way move it. The first frame of a channel now repaints at once.
- Vendored `egui_commonmark_backend` (`src/elements.rs`, `code_block`) differs from the registry copy by one unified hunk with three changes: the copy-button drawing (the earlier UI polish), reading the copy flag with `get_temp`, and removing it instead of storing false. Known limit: the first time a table is laid out egui runs a second pass for that frame, so scrolling up past a new table hitches by one wheel step (the row moves two steps, then none); position is not lost.

### Security (audit 2, docs/audits/2026-12-21-security-audit-2.md)
- **A send the server did not honour is reported** (mtl-p83e, Medium): when you send with burn-on-read (or a priority) and the server answers with a normal post, a red line says "The server did not apply burn-on-read: this message was sent as a normal message". The same check covers the priority level, the acknowledgement request and persistent notifications. For burn-on-read a banner above the message box (shown only in the channel it was sent in) stays, with **Delete message** (the usual confirmation) and Dismiss.
- **Files of a burn-on-read message are view only** (mtl-v0pi): no Save, Open or right-click menu on them, and the picture viewer has no Save, so no copy of one reaches Downloads or the open folder. The ids of such files are remembered when the post is first seen (before it is sealed; at most 5,000, cleared at sign-out), so the Files window and every other list also show them as view only, and the save/open action is refused in code for them. Copies the app left in the temp folder after a crash are now swept after 1 hour (was 24); the open folder is already removed at sign-out and exit.
- **Live preference events are bounded** (mtl-7tir): the set of closed conversations stops growing at 5,000 (as the full list already did), and settings changed by live `preferences_changed` events are written at most once in 2 seconds, and only when a value really changed (at once at sign-out and exit).
- **Open checks the content** (mtl-mwvm): `.docx`, `.xlsx` and `.pptx` must start with the ZIP signature and a `.pdf` must contain `%PDF-` in its first KB, or Open is refused ("its content does not match its name"; Save still works). The macOS quarantine flag is still set by `/usr/bin/xattr` (the app crate has no unsafe code, so no in-process `setxattr`), but now with an empty environment (only `PATH=/usr/bin`) and an absolute file name.
- **Demo and screenshot variables are a build feature** (mtl-ljau): `MATTERLESS_DEMO`, `MATTERLESS_SCREENSHOT*` and `MATTERLESS_THEME` work only in builds made with `--features demo` (and in tests); release and bundle builds ignore them, so they cannot make the app overwrite a file with a picture or switch its config and keychain off. A demo run keeps its window state in a new private folder instead of a predictable file name. `tools/screenshots.sh` builds with the feature.
- **Dependency checks** (mtl-88d6): `deny.toml` (the 5 known "unmaintained" notices accepted one by one with reasons, WTFPL for the video helper's FFmpeg crates, the Ubuntu font licence only for the bundled egui fonts), `tools/audit.sh` (`cargo audit` and `cargo deny`), and a GitHub Actions workflow `.github/workflows/ci.yml` (tests, clippy with `-D warnings`, a release build that must not contain the string `MATTERLESS_SCREENSHOT`, audit and deny on a macOS runner with FFmpeg from Homebrew; no secrets; actions pinned by commit SHA, cargo-audit and cargo-deny by version). `chrono` stays: it is used for local time zones and date maths in nine files and nothing else in the tree provides that, so replacing it is not a small change. A release build was run with `MATTERLESS_SCREENSHOT` set: no picture is written and the app starts normally. Release builds are now stripped (`strip = true`, about 5 MB smaller) and say `panic = "unwind"` explicitly.

### Dialog design system (bead mtl-i6wm)
- Every window that opens over the app now uses one frame and one set of parts (`src/dialog.rs`, `src/kit.rs`; rules in `docs/design/design-system.md`, findings in `docs/design/dialogs-audit.md`): title with an optional caption, an icon **x** close button in the top right corner (the text "Close" pills and "Esc to close" lines are gone), a body that scrolls inside the window, and a pinned footer with the actions right-aligned (Cancel, then the main action; destructive ones in the danger colour; no more hard-coded reds). Windows have fixed sizes (Settings, Admin, Browse/Create/Archived channels, Direct Messages, Files, Threads, Saved, Pinned) or are as high as their content up to the window (confirmations, status, notifications, profile); Browse, Create and Archived channels are now one window of one size with underline tabs. Esc closes, a click outside closes unless edits would be lost (Notification preferences).
- New parts: buttons (primary, secondary, danger, 32 high), labelled field with helper and error text, switch row, segmented control, search field with a clear button, underline tabs, list rows with hover and selected states, section headers, empty states and banners. The dim behind a dialog is darker in the dark theme (110 to 150 of 255). The "Mark N channels as read?" question uses the kit too.
- Migrated: the delete, leave, archive, team, link and admin confirmations, About (and its licence list), Custom status, Notification preferences, Profile card and edit, Browse/Create/Archived channels, Channel details, Direct Messages, quick switcher, message search, Files, Threads, Saved and Pinned, Settings, the Admin console, the emoji picker, Join a team and the category name dialog. Not changed: the picture, video and YouTube viewers (media windows).
- Demo screenshot scenes for every dialog (`about`, `confirm`, `archive`, `create`, `browse`, ...: see docs/dev-screenshots.md). Geometry tests with the real window: a fixed dialog never changes size with its content, the footer stays at the bottom edge, the close button sits in the corner.

### Message priority, acknowledgements and burn-on-read (spec 071, bead mtl-h3d)
- The channel message box gets a **Message priority** button (Standard / Important / Urgent, **Request acknowledgement**, and for Urgent **Send persistent notifications**) and a **Burn on read** flame toggle, each hidden when the server does not offer it (read from the client config). The choice shows as chips above the text (each with an x), is sent with the post (`metadata.priority`, or `type: burn_on_read`), is cleared on send, restored when the send fails, and reset when you switch channel. Replies in a thread have neither.
- Messages show an **IMPORTANT** / **URGENT** tag; one that asks for acknowledgement has an **Acknowledge** button (click again to take it back) and "N acknowledged" with names on hover, kept live by the `post_acknowledgement_*` events.
- Burn-on-read messages: the reader sees **Click to reveal**, then the text with a countdown and **Burn now**, then it is removed everywhere (channel, thread, Pinned, Saved) when its time runs out, on **Burn now** or on the server's `post_burned` event. The time left is taken from the server's clock and kept as a local deadline (never more than the configured duration), so a wrong computer clock cannot extend it (the text also hides if the wall clock passes it, e.g. after sleep). A message that asks for burn-on-read or priority is refused, not downgraded, when the server stops offering it (priority, acknowledgement, persistent notifications or burn-on-read). Followed-thread rows and link quotes never show a burn-on-read text. A burn-on-read message has no reply, reaction, edit or save; notifications say "New burn-on-read message" and never carry its text. Not tested against a live server.
- Demo screenshot scenes `priority` and `priority2`.

- **Formatting bar no longer makes the message list bounce**: turning the bar on or off grew or shrank the message box by a whole row in one frame, so the list jumped 36 pt. The bar now opens and folds over 160 ms (instant with Reduce motion), the list stays stuck to the bottom (or, scrolled up, does not move), and a test measures it. Also fixes a small jump of one item spacing at the end of every height-animated fold.

### Row and section menus (spec 069, beads mtl-yab0.4 and mtl-yab0.5)
- Every sidebar row has a hover **...** button (also Shift+F10 / Menu key on the focused row, and right-click): Mark as read / unread, Favorite, Mute, Notification preferences, Move to... (categories mode), Copy link, Add members..., Leave channel... (not town square) and Close conversation for direct and group messages (sets the `direct_channel_show` / `group_channel_show` preference; the closed conversation leaves the sidebar until opened or unread; refused writes are undone).
- Section titles have a **...** menu in the default grouping too: Mark category as read (batched, at most 200 per click, asks above 20), sort alphabetically / by recent activity for Channels and Direct messages (settings file), and Show 10 / 15 / 20 / 40 direct messages (synced as `sidebar_settings.limit_visible_dms_gms`; default 20 now applies, as on the web). Categories mode gets Mark category as read and Mute category.
- Closed conversations and the DM limit also apply in categories mode and to Alt+Up/Down; a message in a closed conversation re-opens it (one write); closed state and `limit_visible_dms_gms` follow live `preference(s)_changed` events; the app's own unconfirmed change wins over the server's list, and only the newest write's refusal is undone. Menus stay shut under any window. Mark category as read reports when the 200 cap left some.
- Demo screenshot scenes `rowmenu`, `dmmenu`, `catmenu`, `catmenu2` open a menu by themselves. Not tested against a live server.

- **Sidebar top icons centred**: the four icons under the team name are centred in the sidebar width (they were packed to the left).


### Direct Messages window (spec 069, beads mtl-yab0.1 to .3, part)
- New **Direct Messages** window to start a conversation with anyone: search people (active accounts of the team, at most 50), recent conversations when the box is empty, pick one person for a direct message or 2 to 7 for a group message, **Go**. It opens from a **+** on the *Direct messages* sidebar title (also in categories mode), **Cmd+Shift+K** (on Windows and Linux only while no text box has the focus, because Ctrl+Shift+K is the link button there), the quick switcher's new **Create a direct message...** row, and the Browse channels window, whose "New group message" tab it replaces. Answers to older searches are dropped by request number; names are cleaned and the search text is cut to 64 characters. Not tested against a live server.
- The channel **Details** member list opens a person's profile card (with its **Message** button) when you click a name. Still to do for the card: local time, last seen, Add to channel.
- Demo screenshot scenes `dm` and `dm2`.

### UI polish (beads mtl-u78c, mtl-mcyr, mtl-ber3, mtl-5ck2, mtl-2tf6, mtl-olkg)
- The channel header's text pills are now 28 pt icon buttons drawn with the painter (bell, crossed bell, star, pin, file, info, ...): tooltip with the name, accessible name, hover, focus ring, tint while on (a favorite star is filled). Leave and Archive live in a **...** menu. The channel name is never overlapped: what does not fit moves into the menu, leftmost first (this replaces the narrow-width "More" button); the purpose is cut with an ellipsis and has a tooltip.
- The sidebar footer's crowded line is now a row of three icon buttons (Desktop alerts bell / crossed bell, Settings gear, Sign out arrow); the long labels are tooltips and accessible names.
- The thread panel's close button is an icon button; Follow / Unfollow is a compact outlined pill.
- Code blocks show a drawn copy icon (egui_commonmark drew a glyph no bundled font has, a missing-glyph box). The crate is vendored in `vendor/egui_commonmark_backend` with that one change (MIT or Apache-2.0).
- Every dialog already went through the same modal; the backdrop is now one strength per theme (lighter on the light theme). Placeholder (hint) text uses the palette's `faint` colour, checked at 4.5:1; the Log in button no longer fades its label while busy (it says "Logging in..." instead).
- Accessibility: plain icon buttons are labelled buttons; true toggles (Favorite, Mute, Desktop alerts as a checkbox) keep one name and report their state; Tab follows the picture left to right in the header, footer and thread header; Notifications is a bell with a dot (unlike Mute's crossed bell); the code copy button is 28 pt.
- Tests: the real window's header and footer buttons are checked at several widths (28 pt squares, no overlap, inside their bars); contrast of placeholders and icon tints.

### Performance (audit 2026-12-20, P1 fixes)
- Dragging the window edge, opening the thread panel, "Load earlier" and the "New messages" line moving no longer lay every loaded message out again each frame. Measured heights are kept as estimates and only messages near the view are measured again; the first visible message is held in place while that happens. A drag frame at 2 000 messages went from 43 ms to 1.0 ms, at 10 000 from 220 ms to 1.8 ms (headless, `docs/audits/README.md`).
- The thread panel lays out only the replies near the view (3 000 replies: 35 ms a frame before, 1.0 ms now), and a thread is fetched 200 replies at a time and kept to the root plus its newest 999 replies; **Load earlier replies** at the top keeps 1 000 more each click (a thread of over about 10 000 replies says that the newest could not be loaded). With a screen reader connected, the sidebar and lists under 2 000 rows are drawn in full so every row stays in its tree. Not tested against a live server (the paging parameters `perPage`, `direction`, `fromPost`, `fromCreateAt` follow the Mattermost API).
- The sidebar draws only the channel rows near the visible part of the list (rows have one fixed height, the others are gaps): 3 500 channels went from 3.4 ms to 0.9 ms a frame.

### Demo mode and screenshots (developer tool, bead mtl-tslw)
- `MATTERLESS_DEMO=1` starts the app offline with built-in fixture data (a team, 27 channels, direct and group messages with presence, unread counts, a channel of 40 varied posts, a thread, saved messages). No worker runs, nothing is read from or written to the config or keychain, every command is dropped. `MATTERLESS_SCREENSHOT=/abs/path.png` renders one scene (`MATTERLESS_SCREENSHOT_SCENE`, `_SIZE`, `_SCALE`, `_HOVER`, `MATTERLESS_THEME`), writes the PNG and exits. See `docs/dev-screenshots.md`.
- Fixed (found with it): the sidebar's top icon row was drawn over the header's divider in the real window (egui's `ui.put` for the About button moved the layout cursor up by 11 pt; the earlier test used a toy panel). The same `put` pulled the thread panel's content up under its header and moved the "Unfollow" separators in the Threads list; they now use `widgets::put_at`. The first icon is now on the channel rows' icon margin. A test draws the real window in demo mode and checks the row against the divider.
- Fixed (found with it): with the thread panel open, the channel header's eight buttons ran over the channel name; in a narrow column the five that change something (Favorite, Mute, Notifications, Leave, Archive) are now in a "More" menu.
- Fixed (found with it): in the light theme the sign-in text boxes had the page's colour and no outline, so they could not be seen; they now have an outline and the raised colour (both themes). The Log in button's label is centred (it sat at the left edge).

### Transitions (spec 070)
- Subtle fades: the login and main screens, the message list when you switch channel or team, the thread panel, and dialogs and menus (egui's fade, now 160 ms); the category arrow turns when it folds. Nothing repaints unless a transition is running. New setting Display > **Reduce motion** (off by default) makes all of it instant. Also: dialogs fade their backdrop in and rise 8 px, category folding (including Favorites, Channels and Direct messages) animates the rows' height, the splash fades into the main screen, new attachment cards and command notices fade in, a single new message at the bottom fades in, and sidebar rows and the top icons fade their hover highlight.

### No login flash at start-up (spec 068)
- Fixed: with a saved sign-in the login form was drawn from the first frame until the sign-in finished. Now a splash (logo, "Signing in to <server>…", spinner) covers the keychain read, the resume and the wait for the first channel list (at most 10 seconds). After 3 seconds a "Use a different account" link appears. A rejected server shows the login form with the usual message; an unreachable one (no connection, or a 502/503/504 style gateway error; or no answer within 20 seconds of asking) shows "Could not reach <server>", any other failure "Could not sign in to <server>", and both keep the saved sign-in. A keychain that does not answer in 20 seconds shows the form with a note about it. Each sign-in step now gives up after 10 seconds (was 30), so a hung restore cannot hold up a new login for long. Giving up on a restore never revokes the saved token, and its late answers cannot affect a new login. First run, or "Stay signed in" off, shows the form at once.
- The keychain is read off the thread that paints, and the saved theme is applied before the first frame (no white flash for dark theme).

### Saved and Pinned windows (spec 066, bead mtl-8k8)
- Fixed: the Saved window showed rows without content (a message with only a video or picture was an empty line, and nothing but the first line of text was ever shown). The window now draws every message with the same code as the channel (formatted text, pictures, video posters, files, link previews).
- The window is bigger and has search (text, author, channel, file name; capitals and accents ignored, all words must match), filters (channel, person, files, pictures, videos, links, date), sort, "12 of 47", Load more (50 at a time, newest 500), Jump to message, Open thread, Copy link, Unsave with Undo, keyboard (Up/Down, Enter, Delete, Cmd+F, Esc), empty states, and live updates for edited and deleted messages. The same window serves Pinned.

### Security (audit 2026-12-20, `docs/audits/2026-12-20-security-audit.md`)
- Finding 3: on macOS the download (quarantine) flag is now set on the temporary file before it is renamed into place, so the final name never exists without it. If the flag cannot be set, **Open** is refused with a message in the status line (Save and Show in Finder still work, and Save says the file could not be marked).
- Finding 13: every status line is cleaned (hidden and control characters removed) and cut to 600 characters once per frame before it is drawn, whatever set it; server error text is also cut to 300 characters where it is made (`explain`, sign-in, the image proxy), so a hostile server cannot freeze the window with a huge message.
- Finding 12: the "this link goes somewhere else" check now also catches link text that carries a login (`https://paypal.com@evil.example`, also written `%40` or with a full-width `＠`), `hxxps://` text, and text whose first word is an address followed by more words.
- Finding 7: a link-preview card whose title names another site than the link goes to is asked about before it opens, like a link in a message.
- Finding 4: an attached file is opened for upload with `O_NOFOLLOW` (the platform's own constant, from `libc`, now a direct dependency that was already in the tree), so a path swapped for a link after attaching is refused.
- Finding 5: links handed over by the system (`mattermost://`) wait in a single slot (newest wins) and anything over 2048 bytes is dropped at once, instead of an unbounded queue.
- Findings 6 and 11 (part): the queue of live events to the window holds at most 4096; typing and single-person presence events are dropped when it is full, any other event makes the sender wait. Known limit: if the OS stops running the app's update loop for an occluded window while the queue is full, sender threads wait until it runs again (bead filed). Name lookups go out in batches of at most 200 ids, at most 1000 ids wait, and the set of ids already asked is emptied at 5000 (ids with a known name are never asked again).

### Changed
- The sidebar **Alerts** switch is now **Desktop alerts**, with a tooltip saying what it does (notifications on this computer; which messages is set in Settings > Notifications; badges unaffected). The label is part of the click and Space/Enter target. If the system refuses the last notification (e.g. blocked in macOS System Settings), a best-effort hint under the switch says so until one is delivered (macOS does not always report a block).
- The four big buttons at the top of the sidebar (Jump to, Threads, Browse channels, Saved messages) are one row of small icons (magnifier, speech bubbles, compass, bookmark) with an immediate tooltip naming each and its keys, a tint while its window is open, and the Threads unread count as a pill on its icon. The channel list gets the room. New setting Sidebar > **Show text labels on the top buttons** (off by default) puts a word under each icon (spec 067).

### Fixed
- The top icon row in the sidebar sits 7 pt under the team header's divider (it overlapped the header), is packed left (34 pt cells, 4 pt gaps, first icon on the channel-row margin) instead of spread over the width, and its hover highlight is a rounded square with the tooltip below (spec 067).
- Sending a message (in the channel or a thread reply, with or without files) scrolls that list to the bottom when your message appears, even if you had scrolled up. Other people's messages still only stay in view when you are already at the bottom.

### Changed (internal)
- `src/main.rs` split, step 1: the pure post-list helpers and their tests moved to `src/posts.rs` (mtl-zmt.1). No behaviour change.
- `src/main.rs` split, step 2: the `Cmd`, `Evt` and `Key` protocol types moved to `src/proto.rs` (mtl-zmt.2). No behaviour change.
- `src/main.rs` split, step 5a: the sidebar row, its lead and presence types, section titles and the list order moved to `src/sidebar.rs`, and the avatar, day divider and text field widgets to `src/widgets.rs` (mtl-zmt.5). Pure move, no behaviour change; the sidebar, rail and footer drawing that is inline in `main_ui` stays there until that function is split (audit finding 2).
- The message list and the thread panel build their `PostView` through one `post_view!` macro (a method cannot: the thread panel holds `&mut self.thread`), and the 17-term "is a modal window open" test exists once as `App::any_modal` instead of twice (mtl-zmt.4, audit finding 8). The two panels still differ, on purpose and now visibly, in the modal state (the list asks again when it draws, the thread panel uses the value from the start of the frame) and in the inline YouTube card (list only). No behaviour change.
- `src/main.rs` split, step 4a: `PostView`, `draw_post`, the reaction chips, attachments, the quick bar and `clean_name` moved to `src/post_view.rs` (mtl-zmt.4). Pure move, no behaviour change.
- `src/main.rs` split, step 3a: the worker thread, `Session`, the media threads and `handle` moved to `src/worker.rs` (mtl-zmt.3). Pure move, no behaviour change.
- Worker: the 54 one-line `thread::spawn` arms in `handle` (52 of them pooled: 50 through `bg`, Typing and the big presence poll through `bg_once`; `SaveRecent` is latest-wins; `SetUnread` and `SaveFile` moved off the pool) are one `bg(c, out, fail, f)` helper that runs the call on a pool of 6 threads with a queue of 256 (before, one OS thread per command, without limit). Each arm says what it answers if its job panics or the queue is full: the same failure event it sends on a normal error (so rollbacks, spinners and busy flags resolve), or nothing for best-effort calls. Typing and the big presence poll are dropped while one of the same kind is still waiting; the recent-emoji save keeps only the newest list (latest wins, nothing lost). A panic in an inline (ordered) command is reported as an error and the worker carries on. A job still waiting at sign-out is dropped. The ordered commands (send, edit, react, delete, page loads, mark as unread, channel actions) stay on the one worker thread, as documented on `handle`; `Upload` and `SaveFile` keep their own threads. The picture threads are split per kind (avatar, picture and GIF, video poster, emoji) instead of one loop with `unreachable!` arms, and moved to `src/mediathreads.rs` (mtl-zmt.3, audit findings 3 and 7). 9 new tests.

### Paste files (spec 064)
- Copy a file (or up to 5) in Finder and press Cmd+V in a message box: the files are attached, with the same checks as dropped files (folders and links refused, size and count limits), and the file name is no longer pasted as text. macOS only (Explorer sends no text, so no paste event arrives); files win over text; the clipboard is read only when you paste.

### Sidebar pictures and icons (spec 065)
- Each direct message row shows the person's round profile picture (their coloured initials until it loads, or if there is none) with the presence dot at its bottom right (green online, amber away, red do not disturb, hollow grey offline). Group messages show a round badge with the number of other people in the name (9+ above 9; a people icon when the name has no list of people); public channels a globe, private channels a lock, archived channels a box. Pictures are fetched only for the rows on screen (at most 20 new requests a frame), through the same picture loader as messages, and at most 300 stay in memory. A screen reader hears "direct message with Ann, online", "private channel ops" and so on. Settings > Sidebar > **Show profile pictures and icons in the sidebar** (on by default) goes back to the plain list.

### Jumbo emoji (spec 063)
- A message that is only emoji (unicode, or `:name:` of a built-in or server emoji, with spaces or new lines between) is drawn about 2.2 times larger, like Mattermost. Server emoji show as their pictures there (animated ones too). Up to 27 emoji; any other text, a link, code, a mention, an unknown `:name:` or an attached file keeps the normal size. It follows the Text size setting. Main message list and thread panel only.
### Message box redesign (spec 062, bead mtl-y2k)
- The message box (channel and thread reply) is rebuilt like the Mattermost web one: rounded box, text on top, a row of icon buttons below (**Aa**, emoji, paperclip, round **Send**). Everything lines up (the old Attach button, text and Send sat on different baselines), and the icons are drawn by the app (no new dependency).
- Files **upload as soon as they are attached** (picker, drop or paste), shown as cards with a thumbnail for pictures, a spinner and a moving bar while uploading, an error with retry, and an x to remove. Send waits until every file is on the server, then posts them without uploading again. Fixes the red "Uploading 1 file(s)... the message appears when they are done." line that stayed after the message was posted (there is no such line any more; the "Still uploading" note clears itself).
- New formatting bar (**Aa**): Bold, Italic, Strikethrough, Heading, Link, Inline code, Code block, Quote and lists, with Cmd+B, Cmd+I, Cmd+Shift+X, Cmd+Alt+K, Cmd+Alt+E, Cmd+Alt+C, and a read-only **Preview**. It edits the Markdown source (not a WYSIWYG).
- Uploads queue (3 at a time, others show Waiting), a lost one fails after 11 minutes with Retry, waiting files are capped at 200 MB per box and 1 GB in all, and the thread panel's cards are one line high and scroll. Formatting shortcuts need exact keys (Ctrl+Shift+K/E/C instead of Cmd+Alt on Windows/Linux), italic next to a letter uses `*`, and `\r\n` text works.
- The emoji button opens the emoji picker and inserts `:name:` at the cursor.
- Autocomplete: clicking a suggestion row now inserts it for people and emoji too (pressing a row took the focus from the box, which closed the list before the click landed). `@` suggestions skip deactivated accounts and `~` suggestions skip archived channels.
### Account button
- Your picture, status dot and name at the bottom of the sidebar are now one button with one hover highlight, a pointer cursor and a focus ring (Tab, then Enter or Space). Clicking the name opens the same account menu as the picture (status, custom status, Your profile, Admin console) instead of the profile directly. A long name is cut with an ellipsis.

### Admin console shell (spec 060, bead mtl-b37.1)
- New **Admin console** window (profile menu at the bottom of the sidebar, shown only when your server roles allow it): a fixed-size window like Settings, with a left menu of collapsible categories (About, Reporting, User Management, Environment, Site Configuration, Authentication, Integrations, Plugins, Experimental) and one scrolling page on the right. Folding a category or changing page, text size or screen never resizes it. Up/Down move in the menu; the fold state is remembered in the settings file. Enterprise-only pages are not listed.
- What you see follows the server's `sysconsole_read_*` and `sysconsole_write_*` permissions (the system administrator sees everything); a page you can read but not change says so. Roles are read from `GET /users/me` and `POST /roles/names` on a worker thread at sign-in and when the console opens; permission names are kept in memory only, and a late answer after sign-out is dropped.
- The pages are placeholders for now (each says what will be there and its bead). Nothing in the console changes the server yet.
- A shared confirmation dialog for the admin writes to come: names the server, object and effect, the button repeats the verb, Esc or Cancel do nothing, Enter confirms only when the Confirm button has the keyboard focus, optional "type the name to confirm". Not used by any page yet.
- Settings and the Admin console now share one fixed-size window frame (`settings::shell`).

### Channel management (spec 061, beads mtl-7c6, mtl-3pp.2)
- **Rename**: the channel Details window has a Name and type section: change the display name (2 to 64 characters) and the web name (2 to 64 of lowercase letters, digits, `-`, `_`), checked before anything is sent; **Rename...** asks first and names what changes.
- **Make private / Make public** in the same window, with a confirmation (`PUT /channels/{id}/privacy`). The server's refusal (no permission, default channel) is shown in the window.
- **Archived channels** tab in the channel browser lists archived channels the server shows you; **Restore...** asks, then restores (`POST /channels/{id}/restore`). Permanent delete is not offered.
- The sidebar follows `channel_updated`, `channel_converted` and `channel_restored` events by refetching the channel list.

### Settings parity (spec 059)
- The Settings window keeps one size whatever section is shown, with the sections in a menu on the left and a scrolling page on the right (it was resizing, with the sections across the top).
- The sidebar sections (Favorites, Channels, Direct messages) can be folded; unread and open channels stay visible and a folded header shows its mentions. Up/Down move in the Settings menu, and the window no longer resizes with Text size.
- New sections Sidebar, Advanced and Security. Account preferences are read from and saved to the server (clock, message display, link previews, linked pictures, unread grouping, send with Ctrl+Enter), your Mattermost notification settings can be changed (desktop level, first name, @channel, mention words, replies, push, email), and Mattermost settings the app does not have are shown greyed with the reason.
### Added (macOS)
- **`mattermost://` links from outside the app** (spec 056): the app bundle (which already declared the `mattermost` scheme) now handles the system's open-URL event (a new small crate, `url-handler/`, holds the only Objective-C glue and `unsafe`). The link is length-capped and scheme-checked, kept (newest only, for 5 minutes) until you are signed in with channels loaded, and then opens like a link in a message: your server only, another host gets a status note, nothing goes to the system. The official Mattermost Desktop also claims this scheme, so macOS may keep it as the default: use `open -a matterless 'mattermost://…'` or set the default with a tool like `duti`; to undo, set another default or delete the app (see help).

> Upgrading note: this version stores new settings, drafts and recent searches in `config.json`. Going back to 0.3.0 keeps working, but 0.3.0 drops those fields the next time it saves.

### Added (autocomplete, spec 057, bead mtl-7ct)
- The thread reply box completes `@name`, `~channel`, `:emoji:` and `/command` like the channel box (spec 017 left it out).
- `@` and `~` also ask the server (`/users/autocomplete` with the channel and team, `/teams/{id}/channels/autocomplete`) after a 150 ms pause, on their own thread; people of the channel come first, then people seen so far, then others. Late answers are dropped (request number), a failure keeps the local list, names that are not plain words are skipped, at most 20 per answer and 8 rows. The list is 8 rows (was 6), screen readers hear the count and the highlighted row.

### Added (more ways to send files, spec 058)
- **Attach** button next to the message box and next to the thread reply box: opens the system file picker (new dependency `rfd`, MIT, with `objc2-uniform-type-identifiers`; the dialog runs on its own thread so the window never freezes, and counts as a modal window meanwhile).
- **Paste a picture** (Cmd+V with a picture and no text on the clipboard): encoded to PNG on its own thread (refused over 32 megapixels or 50 MB), saved owner-only under the app's cache folder as `image-<date>-<time>.png`, shown as a chip, deleted after sending, on chip removal and at sign-out (leftovers over a day old are removed at start). Links (symlinks) are no longer attached, and the name sent is the cleaned one shown on the chip.
- **Files in thread replies**: chips, upload and post with `root_id` and `file_ids`, same limits, same failure behaviour (text and files return to that reply box, or wait with the thread if it was closed).
- Drop, picker and paste share one check (`attach::add`); a picker or paste started before sign-out is ignored when it finishes.

### Changed (whole-release review fixes)
- Recent searches are tied to the server and user (claimed at sign-in, after both are known), and are not written to disk when drafts are not kept (**Keep drafts between runs** off or **Stay signed in** off). Constitution Principle II and the help say so.
- `config.json` is no longer flushed with fsync on every write (it is still written to a temp file and renamed): the UI thread no longer waits for F_FULLFSYNC. The sign-in file keeps its fsync. A power cut can lose the last seconds of settings or an unsent draft.
- Drafts: the saved copy is only recomputed when a draft text changed, and visiting a channel no longer leaves empty entries behind.
- Sign-out also resets Settings, completion, announcements and typing state; switching team closes the notification-settings dialog and clears the old team's unread counts until the new list arrives; a notification click while a window with edits is open is ignored (with a note) instead of dropping them; leaving the last channel closes the details, files and jump state.
- Link guard rebuilds its names when a user or channel is renamed. The quick switcher's people search runs on its own thread after a 300 ms pause and a failure shows no people instead of an error. The emoji recents are queued for saving at exit. Sidebar sorting caches its lowercase keys.
- **Link pictures without an image proxy**: new Settings option **Load link pictures straight from their sites when my server has no image proxy** (on by default, as before; off means a click per picture). Direct loads run on their own pool of 3 threads with an 8 s timeout, not on the shared picture thread. The help no longer claims the app never loads anything by itself.
- macOS: saved files and Open's temporary copy get the `com.apple.quarantine` attribute (best effort, `/usr/bin/xattr`). The "known gap" below is closed.
- `config.json` has a backup copy (`config.prev.json`, without drafts or searches) that is used when the file is empty or damaged. A wrong value for one setting no longer resets the other settings. A YouTube card's thumbnail always loads by itself, whatever the new picture setting says. The slash command page-open prompt has its own wording.
- The help says what **Play here** contacts (YouTube and Google hosts, a fixed Referer).
- GIFs stay within the promised 32 MB while decoding: frames are cut to 480 px as they are read, and when a GIF passes 36 frames, and again at 74, everything read so far is shrunk further (a few repeated resamplings, so long animations are a little softer); a final shrink fits the frame count.
- `MATTERLESS_DEBUG` prints only the host of an address. The slash command that opens a location asks before opening the browser. Links that egui opens are rewritten to their normalised form. Ids in more API paths are validated. The WebSocket refuses messages over 4 MiB.

### Added (accessibility pass, spec 055)
- Contrast: `src/a11y.rs` has WCAG 2.x luminance and contrast math, and a test that checks every text/background pairing of both palettes against AA (4.5:1 text, 3:1 status dots). Fixed what failed: dark `faint` text (on raised surfaces), light `faint` and `accent` (on the rail and raised surfaces). Links now use the accent colour (egui's default light link blue failed on white).
- Screen-reader names for the painted widgets: sidebar rows (name, presence, unread or mention count, muted, draft, selected), message avatars and names, quick-bar buttons, reply chips, pictures, the status dot, your profile, emoji picker cells, search, pinned/saved and thread list rows; each message is a keyboard stop. A new message in the open channel and the connection-lost banner are announced (AccessKit live regions).
- Keyboard: Tab to a message shows its action bar and the bar's buttons are the next Tab stops (Space or Enter presses). **Cmd+/** opens Settings on the new **Keyboard shortcuts** tab, which lists every shortcut.
- Settings: **Text size** (Small, Default, Large, Extra large; scales the whole window) and **Play animations** (off: animated emoji and GIFs show their first frame only).
### Added (received files, spec 054)
- **Save** on every attachment (file lines, right-click on pictures and videos, the larger picture view): saves to Downloads on click only, streamed to disk (at most 100 MB), temp file then rename, never overwrites (` (1)`), mode 0644. The server's file name is sanitised (one path part, no control, hidden or bidi characters, no leading dots, no Windows device names, at most 120 characters, extension kept). A result line above the message box shows the path with **Show in Finder** (`open -R`, no shell).
- **Open** for an allow-list of types (pictures, PDF, text, audio, video, docx/xlsx/pptx; older Office formats, RTF, CSV, Pages and Numbers are Save-only) by the name's extension only: saved to a private (0700) per-session temp folder and opened with the system; programs, scripts, app bundles, disk images, installers, shortcuts, SVG/HTML and macro documents only get Save, with a warning. The folder is removed at sign-out and exit.
- **Files** button in the channel top bar: the channel's files newest first (picture thumbnails, size, uploader, date), Save/Open per row, Load more (`POST /teams/{team}/files/search`).
- Hardening: a save never recreates the private open folder, leftovers older than a day are swept at startup, answers carry a session number, Retry in the Files window, a note when a save is refused. (Saved files get the macOS quarantine attribute; see "whole-release review fixes" above.)
- New module `src/files.rs` (pure logic with unit tests). No new dependency: there is no save-as dialog (`rfd` is not in the tree and would add a platform toolkit), files go to Downloads.
### Added (teams like the Mattermost desktop client, spec 053)
- Team rail: other teams show a mention count (`99+`) or an unread dot (`GET /users/me/teams/unread`, read at sign-in, after a reconnect, every 60 s and soon after a post in an unknown channel); hover shows the name and count. Teams follow the `teams_order` preference (read only), else alphabetical. Cmd/Ctrl+1 to 9 switch teams.
- **+** on the rail opens **Join a team** (open teams from `GET /teams`, `POST /teams/{id}/members`; a refused join says an invitation is needed). Right-click a team: **Leave team…** with a confirmation (`DELETE /teams/{id}/members/{me}`).
- Live `added_to_team`, `leave_team`, `update_team`, `delete_team` and `restore_team` update the rail; if the open team goes away another opens and the status line says so.
- Counts use `include_collapsed_threads=true` and the `_root` numbers when the server sends them. Switching team keeps unsent attachments per channel.
- New module `src/teams.rs` (pure logic with unit tests). `Team` now reads `delete_at`; deleted teams are not shown.

### Added (sidebar categories, spec 050)
- The sidebar now shows your Mattermost categories (Favorites, Channels, Direct messages and custom ones) from `GET /users/{me}/teams/{team}/channels/categories`, in the server's order, and keeps them live through the `sidebar_category_*` events (any event, a reconnect or one of my own changes makes the app fetch the list again). If the server has no categories or the call fails, the old grouping is used.
- Fold or unfold a category (saved as `collapsed`; unread channels and the open channel stay listed), sort alphabetically, by recent activity or manually, create, rename and delete custom categories, **Move to…** from a channel's menu, Move up / Move down for channels and categories. No drag and drop: egui drag handling could not be checked by eye here, so the menu items are the way to reorder (follow-up bead).
- Favorite and Unfavorite move the channel into and out of the Favorites category; the category is the only source of favorites while categories are in use (the server keeps its `favorite_channel` preference in step). The separate Unreads section is not shown in that mode.
- Server text is untrusted: at most 64 categories and 5000 channel ids each, ids must be URL-safe, names are cleaned, ids no channel has are ignored, a channel no category lists is placed in Channels or Direct messages so it cannot vanish.
- **Experimental and off by default** (Settings > Display > "Use my server's sidebar categories"). Untested against a real server; it writes to your account: `PUT .../categories` (updates, whole objects), `PUT .../categories/order`, `POST` (create) and `DELETE`. With the option off nothing is read or written and the sidebar is as before.
- Writes go out one at a time in the order asked, each built from the latest local state when it is sent; a refetch follows the last one. Ids of channels left this session are not sent back; ids the app does not know are. The order PUT keeps ids of categories the app did not parse. Names are limited to 22 characters (the server's limit), duplicates refused, with a counter. Move to… only offers what the server accepts. Alt+Up/Down follow the sidebar order. A muted category is marked "(muted)" on its title only (its channels are not muted by it).
### Added (custom status and timed Do Not Disturb, spec 051)
- Custom status: emoji (the reaction picker), up to 100 characters and "Clear after" (Don't clear, 30 minutes, 1 hour, 4 hours, Today, This week) from the status menu; shown after your name in the sidebar and on profile cards; expired statuses are never shown (checked against the clock); Clear custom status. Live `user_updated` events update it.
- Do Not Disturb with a duration (Don't clear, 30 minutes, 1 hour, 2 hours, Tomorrow 9:00 local time); the menu shows the end time; no desktop notifications while it is on (unread marks and badges still count).
- New module `src/custom_status.rs` (pure logic with unit tests). `notify::should_show` takes a Do Not Disturb flag.
### Added (third-party notices, spec 052, mtl-5re)
- `THIRD-PARTY-NOTICES.md`: every crate in the macOS binaries and every bundled font/asset with its licence and licence text, generated by `tools/third-party-notices.sh` (offline `cargo metadata` plus python3, nothing installed). `docs/licence-audit.md` judges GPL-3.0-or-later compatibility (no incompatible licence found; the OFL and Ubuntu fonts are flagged for the owner).
- About window: **Third-party licences** opens a scrollable view of that file (built into the program). `tools/bundle-macos.sh` copies the notices and `LICENSE` into the app's Resources. README: Licences section with the source offer. A unit test fails when `Cargo.lock` has a crate the notices do not name.

### Added (search parity, spec 047)
- Search window: matched words are highlighted in each result (case-insensitive, whole words, `word*` prefixes, safe for emoji, combining marks and `İ`); "Load more" pages through up to 200 results; `from:` and `in:` suggestions (people from the server, channels you are in; click or Tab); a hint line with the operators and a warning for a bad `on:`/`before:`/`after:` date; the toggle "Include other teams and archived channels" (`POST /posts/search` with `include_deleted_channels`).
- The last 10 searches are remembered (config file, `recent_searches`, plain text, 256 characters each) and shown as chips when the box is empty, with Clear.
- New module `src/searchq.rs` (pure logic with unit tests). Searches now run on their own thread, send the time zone offset (so `on:`/`before:`/`after:` match local days), and "Load more" always continues the search that produced the results. Recent searches are cleared at sign-out and for a different server or user.
### Added (message formatting parity, spec 048)
- Long messages (over 700 characters or 15 lines) fold behind **Show more** / **Show less**; the state lasts for the session.
- Quotes or lists nested more than 12 deep, and tables over 300 cells or 20 columns, are shown as plain code text instead of being laid out, so a hostile message cannot freeze the window. Tables, task lists, strikethrough and code blocks with a Copy button were already drawn by the viewer; they now have tests. No new dependency (syntax highlighting stays the viewer's built-in one).

### Added (drafts, mentions, hostile text)
- Drafts: what you typed in a channel's or thread's message box is kept per channel and thread when you switch, and across restarts (settings file, owner-only; at most 50, 16,000 characters each, oldest dropped; only for the same server and account; deleted by Sign out). A channel with a draft shows **Draft** in the sidebar. Principle II/III of the constitution now says so (1.3.0).
- `@name` (known people, `@channel`, `@all`, `@here`; yours in bold) and `~channel` (channels you are in) in messages are drawn as links; clicking a name opens the person's card, a channel opens it. Code, links, images and HTML are never touched.
- Hostile text: bidirectional controls, zero-width and other invisible characters are removed from usernames, display and team names, channel names, profile text and messages as they arrive (emoji joiners, variation selectors and legitimate non-joiners are kept). Closes mtl-ghy.
- A link whose text looks like a web address that is a different site from where it goes asks for confirmation, showing the real destination. Closes mtl-6gr.
- Settings: **Keep drafts between runs** (on by default); off, or with Stay signed in off, no draft is written and saved ones are deleted. Drafts untouched for 30 days are not restored. A failed settings write no longer leaves a temp file, stale ones are removed at start, and the settings file is written at most every 5 seconds (always on exit).
- Messages are kept exactly as the server stores them (so Edit and Copy text never change untouched text) and cleaned only for display, keeping the marks scripts need; names are cleaned strictly. Only the three real tag-sequence flags survive; U+FFFC, U+180F and the musical-symbol format characters are removed. File-like link texts (`main.rs`, `README.md`) no longer trigger the link question.
- Already present, so unchanged: Copy text, Copy link and Mark as unread in a message's More actions menu (specs 026, 028, 030).

### Added (settings and light theme)
- Settings window (button next to Alerts at the bottom of the sidebar, or Cmd/Ctrl+,): Display (dark, light or follow system theme; 12-hour, 24-hour or follow-system clock; standard or compact message spacing; time on every message) and Notifications (an app-wide mode and an optional sound). Saved in the config file; older config files still load.
- The app-wide mode sits on top of the account and per-channel notification rules: "As my account is set" changes nothing, "All messages" also notifies for ordinary messages but never in a muted channel, in a channel whose own level you set, or for your own posts, and "Nothing" silences desktop notifications everywhere (unread badges are unaffected).
- "Follow system" is left to egui, so a change of the OS theme is picked up while the app runs. A setting value this version does not know (written by a newer one) falls back to its default instead of discarding the whole config file. Dates in the search, pins and threads lists follow the clock setting.
- Light theme: all UI colors, including the notification dialog and the connection banner, now come from one palette chosen by the setting. Dark is unchanged.

### Added (desktop integration, spec 043)
- **Dock badge (macOS)**: the Dock icon shows the number of unread mentions (`99+` past 99), or a dot when only unread messages wait, and clears at sign-out. Uses `objc2`, `objc2-app-kit` and `objc2-foundation` (MIT or Apache-2.0, already in the tree through winit); the app crate has no `unsafe`. Other systems: nothing.
- **Clicking a notification opens its channel** and brings the window forward (macOS; notify-rust reports a click there only). Other systems show the notification as before.
- **`mattermost://` links**: a `mattermost://host/team/channels/name` or `.../pl/<post>` link in a message opens in the app when `host` is the server you are signed in to (same checks as an https link: host, port, path). A link for another host is not opened and the status line says so. (Opening them from outside the app is covered in the 056 entry above.)

### Changed (connection notice and hidden window)
- The amber banner now shows after 3 failed reconnect attempts in a row, and reads "Connection lost, retrying…" (a one-off blip no longer flashes it). It goes away when the link is back.
- Live events (new messages, unread counts, notifications, the Dock badge) are now applied while the window is minimised, hidden or covered; before, they waited until the window was drawn again.
### Added (notification preferences, spec 044)
- **Notification preferences** per channel (sidebar right-click, or **Notifications** in the top bar): desktop level (Default / All / Mentions / Nothing), unread marks for all messages or only mentions, and ignoring `@channel` / `@here` / `@all`. Saved to the server (`PUT /channels/{id}/members/me/notify_props`), undone with the reason if refused. Mute stays the same setting as "only mentions".
- Desktop notifications, unread marks and the mention badge now follow your Mattermost settings: the channel's level first, then your global desktop level, first-name mentions, custom keywords (whole words, case-insensitive, at most 50), `@channel` / `@all` / `@here` and reply notifications. Before, only `@yourname` and direct messages counted. The rules are a pure, tested function (`notify::decide`); keywords are compiled once when your user is read, and only the first 20 000 characters of a message are scanned.

### Changed (link previews without an image proxy)
- After signing in the app asks the server whether it has an image proxy (`HasImageProxy`, the same setting the official web app reads). When it has none (the proxy address then answers "cannot be parsed"), link preview pictures load straight from their sites, as the official client does: no "Load preview image" click, and each site sees your address. Public `https` hosts only, same size and format limits. A server with a proxy is unchanged: pictures go through it and a direct load needs your click.

### Changed (YouTube cards)
- The YouTube card shows its thumbnail through your server's image proxy and, if the proxy cannot give it (some servers answer "cannot be parsed"), straight from `i.ytimg.com`, which then sees your address. Only YouTube cards do this by themselves. The failure message under the card is gone (a missing picture is just the dark box), and the "Playing…" label stays inside the video.

### Changed (animated custom emoji)
- Animated custom emoji (GIF, animated WebP) now play in the picker and on reaction chips (the first 40 frames of each; about 32 animations are kept in memory, never dropping one that is on screen).

### Fixed (owner feedback, round 4)
- **WebP custom emoji** (most of the ones that showed "…") now load, and link preview pictures and other attached-style pictures may be WebP too (an animated WebP shows its first frame). Adds the `image-webp` crate (MIT/Apache-2.0) through the `image` crate's `webp` feature.
- **Link/YouTube pictures through the server's image proxy**: a server that answers "Requested image url cannot be parsed" gets the same request written two more ways before giving up (the web app's form first); `MATTERLESS_DEBUG=1` shows which.

### Added (YouTube inline, spec 042)
- **YouTube videos now play in place** in the message list (macOS): a click on a card puts the player over the card's picture, with **Larger** (the player window, starting where the video is when the page reports it), **Open in browser** and **Stop** under it. One video at a time, never together with the player window; the same web view and security settings as before (private store, navigation allow-list, no pop-ups, downloads or channel to the app). The one new thing: for **Larger** the app asks the page for the video's current time (a script that returns one number, read back strictly) and nothing else goes from the page to the app.
- The native view is only shown when the whole picture is inside the visible list, has not moved since the last frame (it is hidden while you scroll or resize, so it never trails the text), and no egui menu, tooltip, window, picker or the message's hover bar is over it. Otherwise it is hidden, not destroyed, so the sound goes on like a browser tab. It is destroyed by **Stop**, a channel or team change, sign-out, another card, or the message losing the link. Over the video the wheel scrolls the video, not the list. Not verified on a real screen or with sound (see spec 042).

### Fixed (owner feedback, round 3)
- **Reaction chips no longer move when hovered** (they are drawn by hand at a size that does not depend on the pointer; a new test hovers every part of a message and checks that nothing drawn moves).
- **GIF custom emoji** now show in the picker and on chips (their first frame; they do not animate yet). The size limit for emoji pictures is 1 MB.
- Hovering a custom emoji that has no picture in the picker says why; `MATTERLESS_DEBUG=1 cargo run` prints every failed picture and its reason to the terminal (development aid).
- A link-preview picture that cannot be loaded now says why ("Reason: ...") next to Try again, so a server that answers oddly can be told apart from a picture that is not PNG/JPEG.

### Changed (emoji picker)
- The reaction picker now has every emoji in scrollable categories with a tab bar, "Frequently used" first and the server's custom emoji last; search covers all of them and Enter picks the first hit.
- The "N replies" link shows a hand cursor and underline when hovered; hovered buttons no longer grow by a pixel (this may be what made reaction chips seem to shift; it is painting only, so tell me if the shift remains).

### Added (remember where you were)
- At the next start (and when you switch team) matterless reopens the team and channel you were in, or the default channel (town-square) if that one is gone. Only the ids are kept, in the settings file.

### Added (YouTube)
- **YouTube links** (`youtube.com/watch`, `youtu.be`, `/shorts/`, `/embed/`, also `m.` and `music.`; `https` only, the host must match exactly and the 11-character id is checked) in a message, or in a server link preview, get a **preview card** under the message (at most 2): the title from the server's preview if there is one (else "YouTube video"), a 16:9 thumbnail and a play button. The thumbnail loads by itself, but only through your server's image proxy (`/api/v4/image`), never from YouTube or Google; with no working proxy the card is plain black with the play button.
- Click the card to **play it inside the window** (macOS): a player window with the YouTube player in a native web view (`wry`, WKWebView), **Close** button, Esc, click outside, and **Open in browser**. The web view keeps nothing (private data store), can only go to YouTube and the Google hosts the player needs, opens no pop-ups, downloads nothing, asks for no camera or microphone, and has no channel to the app. It is destroyed the moment the window closes, another window opens, you change channel or team, or you sign out. Playing contacts YouTube and Google (said in the window). On other systems the card opens the browser. "Inline" means in the window above the message list, not inside the scrolling list.
- New dependency `wry` (macOS only; MIT or Apache-2.0).
- **Link preview pictures never dead-end**: when your server's image proxy cannot fetch a picture (for example because the proxy is switched off) the picture's place stays, same size, with a message, **Try again**, and **Load directly from <host>** (per click and per picture, any https site on port 443 with a real host name: no IP literals, `localhost` or local-network names; connections only to public addresses, checked at connect time with a custom resolver; no token, no redirects, no environment proxy, 15 s, same picture limits). A redirect answer from the server's image proxy (proxy switched off) is reported as such and never followed. Before, a failed card picture made the card shrink and left nothing to click. A YouTube card works without its thumbnail (black picture, play button, title).

### Changed (UI polish)
- **Video player**: standard controls drawn as icons: play/pause/replay, back and forward 10 seconds, time, volume slider with a mute speaker, full screen (also a double-click on the picture; Esc leaves it first), a close button on the picture, and a click on the picture plays or pauses.
- **Animated GIFs** now show and play (in the message list and the larger view). The original file (at most 8 MB, 150 frames) is fetched and shrunk to fit memory; only the first 150 frames play; if it is too big or damaged the still preview is shown as before.
- **Sidebar footer**: your picture, name and status are pinned to the bottom of the left panel; **Alerts** is now a switch; **Sign out** has its own place on the second row.

### Added (link previews)
- The OpenGraph previews the server stores with a message (`metadata.embeds`) are shown as cards under it: site, title (a safe link), description as plain text, at most 3 per message. Linked pictures and card pictures are click-to-load (**Load preview image**) and are fetched only through the signed-in server's image proxy (`/api/v4/image?url=`, percent-encoded), never from the other site, with the same limits as attached pictures (8 MB, 4096 px, PNG/JPEG). A server without the proxy just leaves the card without a picture. A message permalink shows a small quote. Everything from the server is cleaned and capped; nothing loads by itself.

### Added (custom emoji, who reacted)
- **Custom server emoji.** The server's list (`GET /emoji`, up to 10 pages of 200, names checked) is read once per sign-in on its own thread. Reaction chips of a custom emoji show its picture (fetched only for chips on screen, `GET /emoji/{id}/image`, PNG or JPEG up to 512 KB and 512 px, shrunk to 64 px, at most 128 pictures kept, least recently drawn dropped first). The reaction picker has a **Custom** section (the first 48, or the hits of your search) and the `:` suggestions include custom names (inserted as `:name: `). Animated GIFs are not decoded (that needs the `gif` feature of `image`, a new library): they, failures and not-yet-loaded pictures stay `:name:`; so does custom emoji in message text and the quick bar. If the list cannot be read the picker shows the server's reason (and asks again when opened).
- **Who reacted**: hovering a reaction chip lists up to 10 people (you as "You"; unknown names are looked up on hover) and "and N more".


### Added (threads view)
- **Threads** at the top of the sidebar (with the number of unread threads) opens a window listing the threads you follow in this team: author, channel, number of replies, time of the last reply, the first line of the first message, and a dot for unread replies. Click one to open its channel and the thread panel; **Unfollow** stops following it; **Mark all read**, **Refresh** and **Load more** (up to 200 threads) are in the window. The thread panel has a **Follow** / **Unfollow** button, and opening a thread with unread replies marks it read. Live `thread_updated`, `thread_follow_changed` and `thread_read_changed` events refresh the list and count (at most every 3 seconds). A server without collapsed reply threads gets a short notice and nothing else changes. The thread panel and channel view are unchanged: replies are still shown under their message.
### Added (profiles)
- Click a person's picture or name in the message list (or the thread panel) for a **profile card**: large picture, name, `@username`, nickname, position, email (only if the server shows it to you) and presence, with **Message** (opens the direct message), **Mention** (adds `@username ` to the message box) and **Copy @username**. Clicking your own name opens your profile instead.
- **Your profile** (click your name at the bottom of the sidebar, or the status menu): edit first name, last name, nickname and position (`PUT /users/me/patch`, only the changed fields are sent). The server's reason is shown if it refuses. Changing the picture and local time on the card are not done.

### Added (channel details)
- **Details** in a channel's top bar opens a window with the channel's name, type, header, purpose and member count, and its members (up to 200, with presence dots when known; "Showing 200 of N" beyond that). In public and private channels the header and purpose can be edited (**Save**), people can be searched and added, and a member can be removed after a confirmation. Direct and group messages show their participants read-only. If the server refuses (no permission) its reason is shown and nothing changes.
- The top bar now shows the channel's header (one line, cleaned) after its name, or the purpose when there is no header.

### Added (slash commands, ~channel completion)
- A message that starts with a command the server lists (or a built-in one: `/me`, `/shrug`, `/away`, `/dnd`, `/online`, `/offline`, `/join`, `/leave`, `/msg`, `/header`, `/purpose`, ...) is run with `POST /commands/execute` instead of being posted, in the channel box and the thread reply box. `//...`, a leading space and paths such as `/usr/bin` are posted as text; any other `/word` is sent to the server (unknown ones come back with its reason and your text). Ephemeral answers show above the message box; a refused command shows the server's reason and gives the text back; `goto_location` only opens pages of this server or https links; status commands refresh the status dot; join/leave/msg refresh the channel list. Commands that need a dialog are not supported (the status line says so).
- Completion: `/` at the start of the message suggests commands (trigger, hint, description from `GET /teams/{id}/commands/autocomplete`, loaded once per team); `~` suggests the team's channels you are in. Same keys as the other suggestions. The thread reply box does not complete yet.

### Added (macOS app)
- `tools/bundle-macos.sh` builds `target/bundle/matterless.app` (icon, bundle id, video helper inside, ad-hoc signed) for local use on Apple silicon. Desktop notifications still show macOS's generic sender.

### Added (logo in the app, About)
- The window uses the matterless icon and the login screen shows the logo. **About** (top of the sidebar, or the link on the login screen) shows the version, licence notice, third-party notices and the source address.

### Added (favorites and muting)
- A **Favorites** section at the top of the sidebar. Right-click a channel or direct message in the sidebar, or use **Favorite** in the channel's top bar. Shared with the web app (the `favorite_channel` preference), loaded once per session (retried at the next refresh if that failed).
- **Mute** / **Unmute** (same places): a muted channel is dimmed, raises an unread mark only for mentions and sends no desktop notifications. Shared with the web app (the channel's `mark_unread` notification setting). Both changes show at once and are undone, with the server's reason, if it refuses.

### Added (new-messages line, mark as unread)
- Opening a channel with unread messages shows a **New messages** line before the first one you have not seen and starts the list there, with a **Jump to latest** button. The line stays until you switch channel.
- **More actions** -> **Mark as unread** makes a message and the newer ones unread; the channel stays unread (badge, line) until you leave it, even while new messages arrive. Marking unread on another device is picked up live.

### Added (permalinks)
- **Copy link** in a message's More actions menu copies `{server}/{team}/pl/{id}`. Links to this server's messages and channels inside messages open in the app (exact scheme, host and port only; other links are unchanged and still only open when they are http(s) without a login).
- Opening a message link, a search result, a pinned message or a saved message now jumps to the message: its channel opens, earlier history loads back to it, and it is scrolled to and marked for a few seconds (this was the known gap that these only opened the channel).

### Added (logo)
- Logo assets in `assets/logo/`: a dashed speech-bubble mark, wordmark (light and dark), one-colour mark, 1024 px app icon master, PNGs from 1024 to 16 px and a macOS `.icns`, with a README on the design, colours and licence. Not yet used by the app itself.

## 0.3.0 (2026-12-19)

### Fixed (release review)
- Uploads, presence and other background answers that outlive a sign-out no longer reach the next sign-in, and an upload stops (and nothing is posted) once you sign out.
- Sound from the video helper is clamped (no NaN or louder-than-full-scale samples); archiving a channel with a long name can be confirmed.

### Changed (message bar)
- Hovering a message shows a bar like Mattermost's: your three most used reaction emoji, add reaction, save, reply, and a "more actions" menu (Edit, Delete, Pin, Copy text). The text buttons Reply, React, Edit, Delete, Pin and Save are replaced by it. The recent-emoji list is shared with the web app through the `recent_emojis` preference (best effort).

### Fixed (emoji names)
- The emoji list now uses Mattermost's own names (bundled list from iamcal/emoji-data, MIT). Emoji such as `:rolling_on_the_floor_laughing:` now show as emoji in messages and reactions; the picker and `:` suggestions search both kinds of name and can pick any emoji.

### Added (pinned and saved messages)
- **Pin** / **Unpin** and **Save** / **Unsave** on messages, with "Pinned" and "Saved" markers; the server's reason is shown if it refuses, and the change is undone. Live pins by others show at once and never mark a message "(edited)".
- **Pinned** in the channel's top bar lists the channel's pinned messages; **Saved messages** in the sidebar (Ctrl/Cmd+Shift+S) lists yours.

### Added (window memory)
- The window opens at the size and position you left it. Only window geometry is stored.

### Added (own status)
- Click the dot on your picture (bottom of the sidebar) to set Online, Away, Do not disturb or Offline.

### Added (channels)
- Ctrl/Cmd+Shift+L (or **Browse channels…** in the sidebar): browse and join public channels with a filter, create a public or private channel, or start a group message with 2 to 7 people.
- **Leave** (with confirmation) and **Archive** (type the name to confirm) in the channel's top bar; the server's reason is shown if it refuses, for example for the default channels.

### Added (presence)
- Direct-message rows show whether the person is online (green), away (amber), do not disturb (red) or offline (grey ring), refreshed every minute and when the server pushes a change; hover a dot for its meaning.

### Added (typing indicators)
- "alice is typing…" above the message box, and the others see when you type.

### Added (keyboard shortcuts)
- Alt+Up/Down switch to the previous/next channel; Alt+Shift+Up/Down to the previous/next one with unread messages. Up in an empty message box edits your last message.

### Added (autocomplete)
- Typing `@name` or `:emoji` in the message box suggests matches; Up/Down, Tab or Enter to insert, Esc to close.

### Added (sending files)
- Drop files on the window to attach them (up to 5, 50 MB each) and send them with the message. If sending fails, the text and files come back.

### Added (message search)
- Ctrl/Cmd+Shift+F opens message search: words, "phrases", `-word`, `from:`, `in:`, `on:`, `before:`, `after:` (the server's own syntax); up to 50 results, click one to open its channel.

### Added (video playback, phase 2)
- Click a video's poster to play it in a window over the app: picture, sound through the default output device (cpal), play/pause (Space), a seek bar (click or drag; dragging shows keyframes, release seeks exactly), Left/Right to skip 5 s, volume and mute, elapsed/total time, Esc or a click outside closes it and stops the helper. One video at a time; a channel or team switch and sign-out close it. Without sound hardware the video plays silently on a wall clock and says so.
- The sound is the master clock; of the pictures that are due the newest is shown and late ones are dropped. A seek flushes stale pictures and sound by a generation number (a `Done('S')` marker with the seek's number). Backpressure is the pipe: bounded queues stop the reader, which stops the helper.
- `video-helper` has a `play` mode: the media still arrives first on stdin, then framed commands (Play, Seek, Pause, Resume, Stop) on the same pipe; replies (Meta, Frame, Audio, Eof, Done, Error) are validated by the app (frame size against the size asked for, sound in whole stereo f32 frames, time ranges, marker numbers, order). The helper exits when stdin ends. Watchdog: killed on 15 s of silence while a reply is owed, on 1.5 GB resident memory, or when the player closes; the helper is always reaped.
- The last two downloaded videos are kept in memory (at most 16 MiB each) so playing a video whose poster was just made needs no second download.
- Phase 3 gaps closed in the helper: rotation from the display matrix (phone videos), sample aspect ratio, BT.601/709/2020 color matrix and full/limited range. HDR tone mapping is still missing (known limit, tracked in beads).
- New dependency: `cpal` 0.18 (Apache-2.0, no optional backends); the lockfile gains its platform audio crates.

### Added (video previews, phase 1)
- Videos up to 16 MB show a poster frame with a play badge and the length. Decoding runs in a separate `video-helper` process (FFmpeg) under a deny-default macOS sandbox, with the media passed on stdin, a 20 s limit, a 1.5 GB memory watch and validated replies. The download has no retry and a 120 s limit. Playing is in the next entry (spec `specs/014-video`).

## 0.2.0 (2026-12-19)

### Fixed (release review)
- Deleting your own reply no longer lowers the thread's reply count twice (our own delete and its live echo).
- A slow picture can no longer hold up avatars: avatars and attached pictures are fetched on separate threads.
- Typed edit text is never thrown away silently: a second Edit is refused while one is open, and unsaved text survives a channel or team switch.
- Quick successive edits keep the original text for the undo; no false "changed by someone else" notice after your own edit.
- Every dialog now keeps Enter/Esc away from the message boxes; sign-out and team switch reset the remaining new state; the delete-tracking set is bounded.
- `Cargo.toml` version 0.2.0; `egui_system_font_provider` is a dev-dependency (used by one test); docs corrected.

### Added (reactions)
- Emoji reactions: chips with counts under messages (yours highlighted), click to toggle, a React button with a searchable emoji picker, and live updates; changes show at once and are undone with the server's reason if refused. Emoji names are validated before they reach a URL.

### Added (edit and delete)
- Edit and Delete on your own messages (hover buttons, inline editor, delete confirmation, "(edited)" marker); edits and deletions by anyone arrive live. Applying an edit or delete is idempotent; a refused edit keeps your text.

### Added (color emoji)
- Emoji are drawn in color: epaint's `color_fonts` is turned on and eframe's system font lookup finds the operating system's own color emoji font (nothing bundled or downloaded, no unsafe code). Symbols that ordinary text fonts also cover (❤ ⚠ ★ ✓) stay flat; without a system color emoji font emoji may show as boxes.

### Added (attached images)
- Pictures attached to messages are shown under the message (click for a larger view); other attachments are listed as "File: name (size)" lines. Only server-made PNG/JPEG previews are loaded, from your own server, with hard size and memory limits, only for messages on screen; at most 16 pictures are kept in memory; sizes reported by the server are clamped.

### Added (avatars)
- Profile pictures next to messages, in threads and in the sidebar footer, with initials as the fallback. Fetched only from your own server on a separate thread, PNG/JPEG only, at most 1 MB, decoded with hard size and memory limits, scaled to 96 px, cached until sign-out.

## 0.1.1 (2026-12-19)

### Added
- License: GPL-3.0-or-later (`LICENSE`, SPDX headers in every source file, `license` in `Cargo.toml`), with a README section on commercial licensing and a no-affiliation note. 0.1.0 was released without a license.

## 0.1.0 (2026-12-19)

First release. Everything below was built and reviewed on `next`; a few known limits are listed in `docs/help.md` ("Not supported yet") and tracked in beads.

### Fixed (release review)
- "Loading…" for earlier messages could hang forever in a busy channel that had been open for hours; now the request pins the oldest post until it is answered.
- After a long sleep or disconnect the newest page can start after everything held; the list now restarts from that page (with "Load earlier messages") instead of leaving an unfillable hole.
- A server-rejected personal access token is no longer deleted from storage (Mattermost shows a token only once); the message says so.
- Message text is prepared once per message instead of every frame, and line-break handling is no longer quadratic; messages over 8 000 *characters* (was bytes) are drawn plain.
- Counters use saturating arithmetic; `Cargo.toml` now has a description, `rust-version = "1.96"` (what the locked dependencies need) and `publish = false`.
- The "Load earlier" reply is matched to the exact request, a gap after a disconnect keeps live posts that arrived first, an edited message with the same length re-renders, and sign-out clears cached message text.
- Docs corrected (README layout and status, CLAUDE.md storage rule, help "Not supported yet"). Constitution 1.2.0 (the development session-file opt-in) is recorded here.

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
