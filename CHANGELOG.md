# Changelog

All notable changes. Newest first. Update this in every commit that changes behavior.

## Unreleased

- **Uploads and pastes use much less memory (bead mtl-dmdy)**: a file is sent straight from disk instead of being read whole first, a pasted picture is written to its file row by row, and thumbnails are decoded one at a time. A file that changes while it uploads now fails with a note. Unit and local-server tests; memory not measured again, not run against a real server.
- **Live updates work behind a web proxy (bead mtl-227)**: the live connection now uses the same proxy as other requests (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`), with an HTTP `CONNECT` tunnel; the server's certificate is checked as before and the proxy never sees the sign-in token. An `http://localhost` server is now always reached directly: before, requests (password and token included) went through the proxy unencrypted (bead mtl-psb7). Tested against a local fake proxy, not a real one.
- **Scheduled messages (bead mtl-9zd)**: a clock button beside Send schedules the message (channel or thread reply), and **Scheduled (n)** in the sidebar lists them to edit, reschedule, send now or delete. Shown only where the server says it offers them (licensed, setting on). Endpoints and rules checked against the server source; unit and demo-window tests; not run against a real server.
- **Threads from the keyboard (bead mtl-l7d)**: in the Threads window, Up / Down choose a thread and Enter opens it. Unit and demo-window tests.
- **Browse channels like the web app (bead mtl-yab0.8)**: the list now has your private channels beside the public ones, a **Channel type** filter (All, Public, Private, Archived), **Hide archived** and **Hide joined**, a result count, **Joined** and member counts on the rows (one `POST /channels/stats/member_count` per page of rows; no count if the server refuses), **Add members…** on joined channels, and **Create New Channel** instead of tabs. Restore moved to the Archived type. At most the first 200 archived channels are listed. Unit-tested; not run against a real server.
- **Updater: downloaded files are checked (bead mtl-6w3h)**: the code that will fetch an update keeps the file only if its size and SHA-256 match the signed manifest, in a new owner-only temporary folder. Nothing calls it yet: "Download" still opens your browser and the app installs nothing. Unit-tested; not run against GitHub.
- **X link previews.** Links to posts on X now get a card with the author and text. The app asks X directly (X sees your address); on by default, with a switch in Settings > Advanced.

- **Links to another team or an unjoined public channel (bead mtl-0pd)**: a message or channel link into another of your teams switches team and then opens it; into a public channel you have not joined it asks **Join # channel?** first and never joins by itself. This also applies to search results and saved messages from other teams. Unit and demo-window tests; not run against a real server.
- **Bot cards and private messages (beads mtl-bje, mtl-l60f)**: message attachments from integrations are shown as read-only cards (no buttons or menus). Messages the server shows to you alone (`ephemeral_message`: hints, bot replies) now appear, marked **Only visible to you**, in the box above the message box, with command answers. Unit and demo-window tests; not run against a real server.
- **Channel management (bead mtl-7c6, spec 061)**: turn a group message into a private channel (choose the team; `POST /channels/{id}/convert_to_channel`), and give or take the channel admin role in Details (`PUT .../members/{user}/schemeRoles`), with admins marked. Rename, public/private and **Restore...** are now offered only when your roles allow them, like the web app (or when the roles cannot be read: then the server decides).
- **Forward and Remind me (bead mtl-1xm)**: a message's **More actions** menu has **Forward** (a comment plus the message's link, which the server shows as a quote to those who may read it) and **Remind me** (30 minutes, 1 hour, 2 hours, tomorrow 9:00, or a typed date and time). As in the web app, only a message from a public channel can be forwarded to another channel, direct or group message; one from a private channel or a conversation can only be shared there, and burn-on-read messages and notices cannot be forwarded. An `@all` in the comment asks first, like a typed message. Unit tests; not run against a real server.
- **Rate limits and reconnecting (bead mtl-7m9)**: a 429 answer is recognised and says how long to wait (`Retry-After`, at most 60 s). Pictures (not link or webhook pictures) and video poster frames wait and try again (three times at most); click-to-play and downloads fail at once; presence polling stops for that round; messages and other changes are never resent by the app. The live connection now waits 3 s, doubling to 60 s plus a random part, between failed attempts (it was a flat 3 s), and honours `Retry-After` there too. Checked against the server's `ratelimit.go`; unit-tested, not run against a real server.
- **Fixed: a slash command ignored burn-on-read and priority (bead mtl-rf9y)**: `/me text` with the flame on posted a permanent message. A command is now refused while either is on, and the text stays.
- **Fixed: burn-on-read text could be saved to disk and later sent as a permanent message (bead mtl-ioiz)**: switching channel cleared the flame but kept the text. The burn-on-read and priority settings now stay with each channel's draft until the app quits, and a draft with burn-on-read on is never written to disk (so it is also not in the Drafts list). Turning the flame on removes an already saved copy at once, undo (Cmd+Z) no longer carries a box's text into another channel or thread or back after sending, signing out forgets the kept settings, and the Drafts **x** leaves a burn-on-read draft alone.
- **Fewer refetches and requests (performance audit)**: webhook pictures have their own cache of 256 (decoded at 96 px) instead of sharing the 16 places of attached pictures, so scrolling a busy webhook channel no longer fetches them again and again. Your account and team roles are asked once per sign-in, so opening a channel makes two rights requests instead of four (a role changed meanwhile shows in the message menu after the next start or sign-in; the server decides either way). A very long word full of `#` no longer slows message layout (16 000 characters: 16 ms before).
- **Recall sent messages (bead mtl-hgep)**: Ctrl+Up / Ctrl+Down (Cmd too) in an empty channel box or reply box steps through the last 20 messages sent from that box, only while the recalled text is unchanged (typed text is never replaced; no suggestion list opens for it). Memory only, cleared on sign-out; burn-on-read texts are not kept. Unit-tested.
- **No emoji the server does not know (bead mtl-5aw0)**: emoji newer than Emoji 13.0 (the server's list comes from emoji-datasource 6.1.1) are no longer offered in the picker, `:` suggestions or quick reactions, since reacting with them fails. They are still drawn when someone types them. Checked against the server's `emoji_data.go`; not run against a real server.
- **File preview (bead mtl-w9hp)**: the larger picture view has **Previous**, **Next** and the arrow keys over the pictures of the channel (or thread). Small text and code files (up to 1 MB) have a **Preview** button that shows them as plain text. When the server allows public links, **Copy public link** copies one (never for burn-on-read files). PDF and audio are still opened with the system (bead `mtl-d0td`). Unit and demo-window tests; not run against a real server.
- **Mattermost theme presets (bead mtl-v3dq)**: Settings, Display, Theme also offers Denim, Sapphire, Quartz and Indigo, with their own sidebar and team rail colours. Hex values come from the web app's source; a few are adjusted to keep WCAG AA (tested), and mention badges are white on the blue sidebars. In every theme, unread sidebar rows now also have a bar at the left and muted rows a crossed bell, so neither rests on colour alone. The choice is local: the account's theme is not read or written, and custom colours are not offered.
- **A sent message shows at once (bead mtl-rlda)**: it appears as **Sending…** under the messages; if it fails it stays there with **Retry** (same `pending_post_id`, so a quick retry is not posted twice) and **Delete**, instead of the text going back into the box. Failed and still-unsent text is saved with the drafts. A burn-on-read send no longer makes the next send wait.
- **More of the web client's keyboard shortcuts (bead mtl-l7d)**: Esc marks the open channel read (also after Mark as unread), Shift+Esc marks all of the team's channels, direct messages and threads read after a question, Shift+Up in an empty box replies to the newest message in its thread, Cmd+. closes or reopens the thread, Cmd+Shift+M opens recent mentions, Cmd+U attaches files, Cmd+Shift+A opens Settings and Cmd+Shift+E the emoji picker (Ctrl instead of Cmd on Windows and Linux). Shift+Up no longer starts an edit of your last message. On Windows and Linux Ctrl+U no longer deletes to the start of the line in a message box.
- **BOT tag and webhook name/picture (bead mtl-b9t0)**: posts marked `from_webhook` or `from_bot` show a BOT tag. A webhook's `override_username` and `override_icon_url` are used only when the server's `EnablePostUsernameOverride` / `EnablePostIconOverride` allow it; names are cleaned and capped; pictures accept plain web addresses only and load through the server image proxy (never around it), or directly under the link-picture setting when the server has no proxy. Webhook posts are never grouped. Search results and linked-message quotes show the name and tag too; long or space-padded names are collapsed and truncated so the tag stays visible; webhook pictures are decoded at avatar size.
- **Clickable hashtags (bead mtl-jlwm)**: a click on `#tag` in a message opens search for it (not saved to recent searches).
- **Automatic Away (bead mtl-76fk)**: the app tells the server when you are active (at most once a minute) and when you have had no input for 5 minutes (`user_update_active_status`), so your dot turns Away and back to Online. macOS uses the system's idle time (also with the window hidden); Windows and Linux only see input in the app window. Away, Do not disturb and Offline that you chose are left alone. A refused request on the live connection no longer drops it.
- **Change your profile picture (bead mtl-d0x)**: **Change picture…** in Your profile uploads a PNG or JPEG of at most 10 MB (`POST /users/{id}/image`).
- **Typing in threads, and a question before notifying a whole channel (beads mtl-8v4i, mtl-8x9x)**: the reply box of a thread now tells others you are typing (`parent_id`) and shows who else is typing in that thread. Sending `@all`, `@channel` or `@here` in a channel with more than 5 members asks first when the server has `EnableConfirmNotificationsToChannel` on; the text stays in the box until you confirm. Unit and demo-window tests; not run against a real server.
- **Emoji skin tones (bead mtl-g8am)**: the emoji picker has a skin tone row (none and five tones); categories and search show and send that tone, using the server's names (`+1_medium_skin_tone`), and reactions and `:name:` text with toned names are drawn. The choice is kept in the account preference `emoji` / `emoji_skintone`, shared with the web app and applied live. Emoji the server has no single-tone name for stay plain. Also fixed: emoji that come in tones (hands, people) were listed under Symbols instead of their own category. Names checked against the server's source; not run against a real server.
- **Channel header and channel intro (beads `mtl-7cnu`, `mtl-60sr`, `mtl-e4y`)**: the top bar has a member count button (opens the details window; one `GET /channels/{id}/stats` per channel visited, at most every 5 minutes) and a click on the header or purpose shows both in full as Markdown, with the same protections as messages (no pictures, disguised links ask first). Above the oldest message an introduction says where the channel begins, shows header and purpose and offers **Add people**. The long-purpose bug (`mtl-e4y`) was already fixed by the earlier header layout; a test with a long header now covers it. A channel trimmed to its newest 500 messages by live ones offers **Load earlier messages** again.
- **Edit history, and editing or deleting other people's messages (spec 073, beads mtl-044a, mtl-fo2h)**: click **(edited)** on your own message to see its earlier versions (`GET /posts/{id}/edit_history`; the server allows the author only, so only your markers are clickable; 50 at most, cleaned, plain text). With `edit_others_posts` / `delete_others_posts` (your system, team and channel roles added up, asked when a channel is opened) the message menu offers **Edit** / **Delete** on others' messages, never on burn-on-read ones; saving over someone's message and deleting it both ask first. The server decides. Endpoints were read from the Mattermost source, not run against a server.
- **System messages and dates in the message list (beads mtl-eii1, mtl-jav0, spec 073)**: joins, leaves, adds, removals, renames, header and purpose changes show as muted one-line notices (live ones too; none notify, join and leave ones never count as unread, and another one arriving in the open channel marks it read); automatic replies show as ordinary messages. New setting **Show join and leave messages** (Settings, Display), kept on the server as `advanced_settings/join_leave`; notices about you always show. Day lines now say Today and Yesterday and add the year for other years; hovering a message's time shows the full date.
- **Admin console: Channels page, read-only (spec 060, bead mtl-b37.7, read part)**: a table of the server's channels (name, web name, team, Public or Private, Active or Archived, purpose) with server paging and search (`POST /channels/search` with `term`, `page`, `per_page=50`, answers `{channels, total_count}`), a type filter (`public` / `private`) and an archived filter (`include_deleted` for any, `deleted` for archived only), archived channels dimmed, and a detail view (name, team, type, purpose, header, created, and the member count from `GET /channels/{id}/stats`, read only when a channel is opened). Fields are cleaned and capped, ids checked, answers to an old query ignored, rows dropped when the console closes; a 403 says you lack the Channels read permission. Private channel names appear only if the server sends them and are never logged. The list's paging helper is shared with the Teams page. Archive, privacy, members and roles come later. New demo scene `adminchannels`. Not run against a real server.
- **Docs: everyday client parity matrix (spec 073)**: `specs/073-client-parity/` lists what the Mattermost web client does for everyday (non-admin) use and what matterless has, per area (composer, message list, channels, threads, presence, notifications, account, shortcuts, accessibility, themes, teams, deep links, file preview, performance and offline), with endpoints (docs, not tested), phases and a bead for every gap; 20 new beads (label `parity`) were filed. Overall about 65% by a rough count (see the reliability note in the file). Search, settings, left panel and admin console keep their own matrices. No code changed.
- **Admin console: Teams page, read-only (spec 060, bead mtl-b37.6, read part)**: a table of the server's teams (name, web name, Open or Invite only, status, description) with server paging for the list (`GET /teams?page&per_page=50&include_total_count=true`) and for search (`POST /teams/search` with `page` and `per_page`), archived teams dimmed and marked (the server cannot filter them out), and a detail view (`GET /teams/{id}`, `/teams/{id}/stats`: description, access, who may join, allowed domains, member count, created). The invite id is never read into the app. Fields are cleaned and capped, ids checked, answers to an old query ignored, rows dropped when the console closes; a 403 says you may list no teams, and a search the server will not page (an account that may list only public or only private teams) is retried unpaged and says so. Archive, privacy, members and roles come later. The table is now shared with the Users page. New demo scene `adminteams`.
- **Browse channels pages through the server (bead mtl-3pp.4, spec 023)**: the list no longer stops at 1000. It asks `GET /teams/{id}/channels?page&per_page=200` (the server's maximum, sorted by display name) one page at a time and fetches the next when the scroll nears the end; only the rows on screen are drawn. At most 5000 rows are kept (then a note says to type more of the name; the filter box still uses `POST /teams/{id}/channels/search`, which the server does not page, so its answer is capped the same way). Every request has a number: answers for an old filter, a reopened window or a page out of turn are dropped, and a job still queued when a newer request arrives is skipped. A failed later page keeps the rows and shows **Try again**. A page that adds no new rows ends the list. Unit-tested; not run against a real server.
- **Sidebar categories: drag and drop (beads mtl-8b1, mtl-yab0.14)**: with the server's sidebar categories on, drag a channel or direct message to a place inside its category, into another category (the line shows where it lands; Favorites and your own categories take anything, Channels only channels, Direct messages only direct and group messages), or drag a category title to reorder the categories. Escape cancels, and the list scrolls while a drag is held near its top or bottom edge. A drop sends exactly what **Move to**, **Move up/down** and **Move category up/down** send (`PUT .../categories` with the whole source and destination categories, `PUT .../categories/order` with every category id); a refused change is undone by the refresh that follows and the reason shows in the status line. A drop inside an alphabetical or recent category turns it to manual order, as Move up/down does; Direct messages keeps no order on the server, so a drop there is only a move. Rows and titles say "draggable" to screen readers; the menus stay the keyboard way. Not done: dragging teams in the rail (writes the `teams_order` preference; needs the team list's own optimistic write, bead mtl-yab0.14 stays open for it). Unit-tested (drop maths, an App-level drop, a whole pointer drag with Escape); the server rules were read from the Mattermost source, not run against a server.
- **Admin console: Users page, read-only (spec 060, bead mtl-b37.4)**: a table of the server's users (name, email, role, last activity, status) with server paging (`GET /users?page&per_page=50`, one page held at a time), search (`POST /users/search`, first 100 matches), role and Active/Deactivated filters, and a detail view (`GET /users/{id}`, `/users/{id}/teams`: profile, roles, sign-in method, MFA, teams, dates). Names and emails are cleaned and capped, ids checked, answers to an old query ignored, rows dropped when the console closes. A 403 says you lack the permission. No write actions yet (mtl-b37.5). New demo scene `adminusers`. A search capped at 100 matches says so (and warns that the Deactivated filter may be hiding people); a failed team list shows its reason; closing the console keeps the request counter so slow old answers are ignored.
- **Channels follow membership changes live (bead mtl-3pp.1)**: being added to or removed from a channel (`user_added`, `user_removed`, only when the event names me or no user, and no other team) and a deleted channel (`channel_deleted`) now refetch the channel list, at most once a second like the other channel events, so the sidebar is right without a reload. If the channel I am reading disappears this way, the next channel opens (town square first) and the status line says "That channel was removed, archived or deleted." (the list omits archived channels, so an archive by someone else looks the same); unsent text in it is dropped with a note, and its unread marks, drafts and attachments are forgotten (so the taskbar badge cannot stick). A channel just joined or opened here is not dropped by an older list. Browse, create, join, leave, archive, restore and group messages already existed (specs 023, 061). Unit-tested (event parse); not run against a real server.
- **Profile card from everywhere, with local time, last online and Add to channel (spec 069, `mtl-yab0.3`)**: the card now opens from a direct message row (**View profile** in its menu) and from the quick switcher (Shift+Enter, right-click or Shift+click a person), as well as from member lists, pins and search authors. New on the card: their local time (the account's time zone, automatic else manual; a name the zone database does not know, or over 64 bytes, is ignored), a System admin role line, **Last online** for someone away or offline (one `GET /users/{id}/status` per card opened), and **Add to channel** (your open and private channels, 50 at most; the server decides whether you may, and its refusal shows in the status bar). A card never shows another person's answers (answers are matched by user id). New dependency `chrono-tz` (MIT/Apache-2.0, flagged unmaintained by RustSec: ignored in `deny.toml` with the reason). Pure rules have unit tests.

- **Unread count on the window title, the Windows taskbar and Linux launchers (spec 072)**: the window title now follows the Dock badge rule on every platform: `(3) matterless` for mentions (`99+` above 99), `• matterless` when only unread, plain `matterless` when nothing waits (it was mentions only); sent only when it changes (the icon badge is also re-sent when the window regains focus, and the Linux launcher count is cleared at exit). Windows: a red taskbar overlay badge (`9+` above 9, a dot for unread-only, with a screen-reader description) drawn in code and set with `ITaskbarList3::SetOverlayIcon`, in the new `taskbar-badge` crate (one of two crates with `unsafe`, documented SAFETY comments, `windows` crate already in the tree). Linux: the `com.canonical.Unity.LauncherEntry` count over D-Bus (`src/launcher.rs`, zbus 5 already in the tree through eframe, nothing happens without a session bus). Same trigger as the Dock badge, no new setting. Label, title, launcher arguments and the badge bitmap have unit tests; the Windows and Linux code was written on a Mac and is not yet tried there.
- **Update check is on in builds from this commit**: `src/update_key.rs` holds the real public key (the matching private key stays with the maintainer, offline, and in the `release` environment secret `UPDATE_SIGNING_KEY`). New workflow `manifest.yml` (by hand, after the three installer workflows have attached their files to the draft, approved in the `release` environment) writes `latest.json` from the installers, signs it, verifies it against the compiled key and attaches `latest.json` and `latest.json.sig` to the draft; it refuses a published release, a tag not on `main`, and the placeholder key. 0.5.0 builds carry the placeholder, so they never check; the first release with the real key does.

- **`mattermost://` links on Windows and Linux, one instance per user (spec 072, bead mtl-ff4v.13)**: the app reads a `mattermost://` link from its command line (same strict check and same server rule as the macOS path) and a second launch hands its link to the running instance and exits, or just brings the window forward when it has no link (`src/instance.rs`: an OS file lock that a crash cannot leave stuck, a loopback port, and a random token in an owner-only file). The Windows MSI now registers the scheme for the installing user (HKCU) and the Linux desktop file declares `x-scheme-handler/mattermost` with `%u`. **This takes `mattermost://` links from the official Mattermost client for that user**; docs/help.md says how to give them back. Written and unit-tested on macOS only; not run on Windows or Linux.
- **Docs**: the maintainer installed the 0.5.0 Windows MSI and used the app on Windows; it worked. Linux packages are still untried by hand.

- **Drafts and Recent mentions entries (spec 069, `mtl-yab0.15`)**: two entries at the top of the sidebar list. **Recent mentions** runs the ordinary message search for `@your-server-username` (the name the server knows, not the login text) and shows the usual results window; it is not added to your recent searches, leaves an already open search alone, and says so in the status bar when the username or team is not known yet. **Drafts (n)** appears while you have unsent channel messages; unfold it to see each one (channel, first line, age on hover; a channel that is not in the open team, or that you left or archived, shows as Unavailable channel and cannot be opened); a click opens the channel with the text back in the box, the small x deletes the draft. Local only: it lists the drafts the app already keeps in the settings file (none when Keep drafts between runs is off); nothing is sent to or read from the server. Thread reply drafts stay as they were (not listed). The Threads unread pill already existed.
- **Join a team with an invite link or code (bead mtl-bil)**: the Join a team window has an **Invite link or code** field. It accepts a bare code, a team link (`/signup_user_complete/?id=`) or an emailed link (`&t=` token), only for the connected server (scheme, host, port and path are checked; no login in the address; nothing is ever opened), and calls `POST /teams/members/invite`. Clear messages for an invalid or expired code and for a refusal; already a member just opens the team. Pure parsing has unit tests.
- **Filter by unread (spec 069, `mtl-yab0.9`)**: a funnel button left of Jump to in the sidebar (and Cmd+Shift+U / Ctrl+Shift+U) lists only unread channels and the open one, in both the app's own sections and the server categories; empty sections and the Add Channels row are hidden, and a note shows when nothing is unread. Client side and per session (not saved, as in the web app). The top row now has five buttons (text labels take 4 pt less padding to fit). "Show unreads first" was already the Unreads section (Settings > Sidebar).
- **Windows release files**: `SHA256SUMS-windows` listed the WiX debug file (`.wixpdb`) that is never uploaded, so the tag build's attach job failed on its checksum check (pull request runs do not run that job). It now lists only the `.msi` and the `.zip`.

- **Release build, dmg step**: the first release dry run failed silently after signing (exit 1, no message). `tools/sign-macos.sh` now reports which dmg step failed (create, sign, attach, detach) and retries a busy detach.

## 0.5.0 (2026-12-21)

- **Release hardening (from the whole-release review and the audits of 2026-12-21)**: `update-tool` now recognises the real Windows (`matterless-<v>-windows-x86_64.msi`) and Linux (`matterless_<v>_amd64.deb`) file names, so `make-manifest.sh` no longer fails on Windows and skips the .deb; the three release workflows tolerate a concurrent draft creation and the Linux one also checks that the tag is on `main`; `tools/check-secrets.sh` also catches signing keys, bare tokens, bearer headers, base64 certificates, passwords with symbols, and `.p8`/`.b64`/`.bak` files (case-insensitive; `*.p8` is git-ignored).

- **Windows installer, built and tested in CI (spec 072, phase 1b)**: `packaging/windows/` builds a per-user `.msi` with WiX 4 (no admin, `%LOCALAPPDATA%\Programs\matterless`, Start-menu shortcut, uninstall entry, a newer MSI upgrades an older one, LICENSE and notices installed; the `mattermost://` scheme is not registered yet because the app does not read the link on Windows) and a portable `.zip`; new `.github/workflows/package-windows.yml` builds and test-installs it on pull requests and attaches it to the draft release on a tag. Unsigned. `tools/make-ico.py` builds `assets/logo/app-icon.ico`. Nothing is published yet.
- **Linux packages, built and tested in CI (spec 072, phase 1c)**: `packaging/linux/build-deb.sh` (plain `dpkg-deb`, Depends computed with `dpkg-shlibdeps` plus the libraries opened at run time), `build-appimage.sh` (binary, desktop file, icon and notices; appimagetool 1.9.1 pinned by URL and sha256) and `.github/workflows/package-linux.yml` (ubuntu-22.04, tests both packages on the runner; on a version tag it attaches them and `SHA256SUMS-linux` to the draft release). Nothing is published; the desktop file does not register `mattermost://` until the app reads a link from its command line.
- **Update check, notice only (spec 072, phase 2a and the notification half of 2b)**: about once a day (30 s after start, then every 24 h) and from About > Check for updates, matterless fetches `latest.json` and `latest.json.sig` from the newest GitHub release and says in a quiet bar when a newer version exists (What's new, Download, Later, Skip this version; About shows the last check; Settings > Advanced > Check for updates, on by default). The manifest is trusted only with an ed25519 signature that verifies against the public key compiled into the app (`src/update_key.rs`, **a placeholder until the maintainer sets it: with the placeholder the check is off**); the version must be strictly newer; downloads must be exact `https://github.com/tjdownes/matterless/releases/download/v<version>/<file>` addresses; redirects only to GitHub's release hosts; 64 KB cap, 15 s timeout, no cookies, no identity in the request. **Nothing is installed or written to disk**: Download opens the file in the browser, the in-app install is the next task. New crates `update-core` (the rules, shared) and `update-tool` (keygen, manifest, sign, verify; not in the app), new dependency `ed25519-dalek` 3 (BSD-3-Clause), `tools/make-manifest.sh`, docs/releasing.md and spec 072 (trust model, key rotation).
- **FFmpeg licence notices and source offer (macOS dmg)**: the owner decided to ship the bundled Homebrew FFmpeg (GPL-3.0-or-later with x264 and x265) with notices and a source offer. New `tools/ffmpeg-notices.sh` generates `THIRD-PARTY-FFMPEG.md` (the 12 bundled packages with licence and texts) and `SOURCE-OFFER.md` (source URLs and sha256, configuration, three-year offer, how to rebuild or replace the libraries); both go into the app's Resources and the dmg's `Licenses` folder (which `tools/sign-macos.sh` verifies), the About window lists the notices, and the release workflow attaches the offer and the library source archives to the release. The decoder-only FFmpeg (mtl-ff4v.12) stays a later improvement.
- **macOS release build, not yet run in CI (spec 072, phase 1a)**: `tools/bundle-macos.sh` now copies the FFmpeg libraries into the app (`Contents/Frameworks`, relinked), so video previews no longer need Homebrew on the Mac (the video sandbox allows reading that folder); the libraries are built for the macOS of the Mac that built them, so video needs a macOS at least that new. New `tools/sign-macos.sh` signs with Developer ID and the hardened runtime, builds the dmg, notarizes and verifies it (a dry run without credentials makes an ad hoc dmg and says what it skipped). New `.github/workflows/release.yml` (tag or manual run) builds it on a macOS runner and attaches it to a draft release; `docs/releasing.md` says how. No installer is published yet.
- **Burn-on-read, the author's view (spec 071)**: your own burn-on-read message shows who has read it (`READ BY 1 OF 3`, live), the two server-side timers (`DELETES UNREAD IN 6D 17H`, then `DELETES FOR EVERYONE IN 04:32`) and **Delete for everyone**. Readers are told this post's own reading time. Spec 071 corrected: the author can delete at any time. Untested against a live server.
- **Windows and Linux build work (spec 072, phase 0)**: CI now tests, lints and builds on macOS, Windows and Linux. Downloaded files get the Mark-of-the-Web on Windows. The app no longer depends on the macOS link-handler crate elsewhere. Video stays off outside macOS until it has a sandbox. Nothing has been run on Windows or Linux yet.
- **Checks before commit and push**: `tools/check.sh` (clippy with warnings as errors, and all tests, in parallel) runs from the pre-commit hook (when code changed) and the pre-push hook, as CI does.
- **Docs**: README rewritten (logo, CI and release badges, where to get matterless, measured statistics from the new `tools/stats.sh`, platforms, roadmap); `docs/help.md` has a table of contents, grouped sections, and its duplicated team rail and video player text merged.

## 0.4.0 (2026-12-20)

> Upgrading from 0.3.0: nothing to do. Settings, drafts and recent searches are new fields in `config.json` (all optional, a missing or wrong one falls back to its default); the keychain entry (service `matterless`, one per server) is unchanged, so you stay signed in. Going back to 0.3.0 works, but 0.3.0 drops the new fields the next time it saves.
> Used by the maintainer against one self-hosted server (Entry edition); burn-on-read is still being tested there, and other servers, versions and editions are untested. See "Known limits" at the end.

### Added
- **Teams**: a team menu (click the team name: Invite people, Team settings, Manage members, Create a team, Join another team, Leave team), Create a team, Invite people (addresses or a copyable invite link), Team settings (name, description, public or private, allowed email domains, Regenerate invite link), Manage members (make or remove admin, remove). Team pictures are shown in the rail and in Team settings. The rail shows unread counts, Join a team and Leave team; live team events update it. A **+** button in the sidebar header has Create new channel, Browse channels, Open a direct message, Create new category and Invite people.
- **Direct Messages window**: start a direct or group message (2 to 7 people), recent conversations, from a **+** on the sidebar title, Cmd+Shift+K or the quick switcher. Profile cards open from the channel member list.
- **Sidebar menus**: a **...** menu on every row (mark read or unread, favorite, mute, notification preferences, move, copy link, add members, leave, close conversation) and on every section title (mark as read, sort, how many direct messages to show). Sidebar categories (the server's own; experimental, off by default): fold, sort, create, rename, delete, move. Round profile pictures and icons on rows; the sections can be folded.
- **Message priority, acknowledgements and burn-on-read** (when the server offers them): Important and Urgent tags, Acknowledge, and messages that disappear after reading.
- **Channels**: create (the web app's form), browse, join, leave, archive, restore, rename, make private or public, group messages, the channel's Files list, channel details with members.
- **Message box**: rebuilt like the web one (formatting bar with shortcuts, emoji, files that upload as soon as they are attached with thumbnails, paste a file or picture, attach button, also in thread replies); autocomplete for people, channels, emoji and slash commands in channel and thread; jumbo emoji; Show more on long messages; search with highlights, operators and recent searches.
- **Received files**: Save and Open (an allow-list of types, content check, macOS quarantine flag), channel Files list.
- **Saved and Pinned windows** with search, filters, sort and paging; a Threads list.
- **Custom status** and timed Do Not Disturb; per-channel notification preferences; Dock badge; clicking a notification opens its channel; `mattermost://` links from outside the app open in matterless (macOS).
- **Video and YouTube**: video posters and playback with sound in a sandboxed helper (needs FFmpeg from Homebrew), YouTube cards that play in place (macOS), animated GIFs and animated custom emoji, WebP pictures, link preview cards.
- **Settings window** (left menu, fixed size): theme (dark, light, system), clock, text size, Play animations, Reduce motion, notification options, sidebar, Keep drafts, server-synced account preferences. Light theme. Drafts and the last team and channel are remembered.
- **Admin console preview** (off by default: Settings > Advanced; only if your roles allow it; its pages are placeholders, nothing in it changes the server yet).
- **Accessibility**: screen-reader names for painted widgets, keyboard reach for message actions and menus (Shift+F10 on a row), contrast checked against WCAG AA, Cmd+/ opens the keyboard shortcuts.
- **Look**: one dialog design for every window (icon close button, one frame, one set of controls), fades between screens (off with Reduce motion), a splash instead of a login flash at start-up, icon buttons in the channel header, sidebar top and footer.
- **About** shows the version and a **Third-party licences** view (`THIRD-PARTY-NOTICES.md`).

### Changed
- The four big sidebar buttons are one row of small icons with tooltips; **Alerts** is **Desktop alerts**; the connection banner shows after 3 failed reconnects ("Connection lost, retrying...") and live events are applied while the window is hidden.
- Link pictures from servers without an image proxy are loaded straight from their sites (on by default; a Settings switch turns it off).
- `config.json` is written without a flush on every save (a temp file and rename keep it whole) and has a backup copy (`config.prev.json`, without drafts and searches).
- Sending a message scrolls the list to the bottom even if you had scrolled up.

### Fixed
- Regenerate invite link and Restore channel sent the wrong HTTP verb (a POST without a body went out as a GET), so they could not work on a real server.
- Team settings > Access: the Regenerate invite link button is aligned with the invite link (it sat on the footer line); the window scrolls when small.
- Sidebar section titles: the **+** no longer disappears when the pointer moves onto the **...**.
- Team pictures were never loaded (the rail showed initials only).
- The message-priority button opened nothing; setting priority, burn-on-read or files no longer makes the message list jump; the formatting bar no longer makes it bounce.
- Light theme: sign-in boxes have an outline; the Saved window shows the whole message; the channel header no longer overlaps the channel name next to the thread panel.
- Link preview and custom emoji pictures that failed (WebP, servers whose proxy cannot parse a URL) now load or say why.

### Performance
- Opening a channel or thread, dragging the window edge, "Load earlier" and the thread panel lay out only the messages near the view (3 000 replies: 35 ms a frame before, 1 ms now); the sidebar draws only visible rows (3 500 channels: 3.4 ms to 0.9 ms).
- A memory leak per message drawn is fixed; "Load earlier messages" stops at about 3 000 held messages; an uploading file no longer keeps the app repainting at display rate.
- Threads load 200 replies at a time.

### Security
- A secrets guard: `.gitignore` for secret files and `tools/check-secrets.sh` in the pre-commit hook and CI.
- Two audits (2026-12-20, 2026-12-21): `docs/audits/`. Highlights: the quarantine flag is set before a download gets its final name; Open refuses files whose content does not match their name; files of burn-on-read messages are view only; a send that the server did not honour (burn-on-read, priority) is reported; status lines and server error text are cleaned and cut; links with a login in their text (`paypal.com@evil`) and look-alike link text ask first; uploads open with `O_NOFOLLOW`; `mattermost://` links wait in one slot, capped at 2 KB; the live event queue, the set of closed conversations and preference writes are bounded.
- The demo and screenshot variables exist only in `--features demo` builds, never in a release.
- Dependency checks (`cargo audit`, `cargo deny`, `tools/audit.sh`) and a CI workflow; the release binary is stripped.
- Third-party licences: `THIRD-PARTY-NOTICES.md` and `docs/licence-audit.md`. Open point recorded there: the bundled fonts (Inter, Noto Emoji, Ubuntu-Light) are under the SIL OFL and the Ubuntu Font Licence, which the FSF lists as GPL-incompatible as licences for programs; they are embedded as data (aggregation) and kept.

### Known limits (read before relying on it)
- Written from the web client and the server source, and used by the maintainer against one self-hosted server (Entry edition). Confirmed there: message priority, team creation and invitations, member and team settings, sidebar categories. Burn-on-read is being tested now. Other servers, versions and editions are untested.
- The screens were checked by tests, not all by eye (transitions, Saved, splash, compact sidebar buttons).
- Not yet: team icon upload, joining with an invite link, the profile card's local time and last seen, the Admin console pages, multiple servers, channel roles, a native save-as dialog.
- The app bundle is signed ad hoc and uses Homebrew's FFmpeg from `/opt/homebrew`: it is for this Mac, not for handing to others.
- Live updates do not honour a web proxy (normal requests do).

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
