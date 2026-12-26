# Security audit 9, 2026-12-25

Read-only audit of `next` at `f8b0820`. The base is `1d63569`, the commit of audit 8's report; audit 8 itself read `next` at `28b7fc0` (up to PR 115), so everything merged after that up to PR 139 is in `git diff 1d63569..origin/next`: updater and release tools, Admin console batch B, video, PDF and formula helpers, tray, link handler and notifications, draft sync, the change from chrono to jiff, the removal of webpki-roots, people and teams, permalinks and links between servers, integration forms, search, the file viewer and live preferences. Model: `claude-opus-5-6`.

**0 P1, 0 P2, 2 P3, 4 Info. Nothing urgent.** I found no way for a message, file, form, link or server to run code in the app, to write outside the chosen folder, to get one server's token to another host, or to install an unsigned or older update. Both P3 findings are about burn-on-read files that stay in memory after the message is gone.

`tools/audit.sh` passed (exit 0): cargo audit (1691 advisories, 691 dependencies) reported nothing, cargo deny reported advisories, bans, licenses and sources ok, and the third-party notices are up to date. cargo deny still warns `advisory-not-detected` for the four ignore entries (`deny.toml:8-11`), as in audit 8. `cargo test --workspace` passed on macOS (ignored tests, among them all that need a server, were not run).

## P3

### 1. A picture still loading when its message burns is kept
- **Where:** `src/drain_media.rs:93` (`on_picture`) and `:21` (`on_animation`) store the decoded picture for any file id; `src/drain.rs:60` does the same for a video's length. `scrub_burn` (`src/main.rs:2467`) removes the entries once and tells no worker.
- **Trigger:** a burn-on-read message with a picture burns (timer or **Burn now**) while the picture is still being fetched or decoded. A slow connection is enough; a server can delay the file to make it certain.
- **Result:** the picture arrives after the clean-up and stays in memory until 16 newer pictures (64 for video posters) push it out, or the session ends. It is not drawn and never written to the disk by the app; someone needs a memory or crash dump, or swap.
- **Checked:** a throw-away test (not committed) called `scrub_burn` and then `on_picture` for the same file: the picture was there.
- **Fix:** drop answers for files of a burned message, with that test. Bead `mtl-2pd6`.

### 2. The worker keeps the last two whole videos after their message burned
- **Where:** `VideoCache` in `src/mediathreads.rs:23`, filled at `:67` (player) and `:217` (poster), also for burn-on-read files.
- **Trigger:** open a burn-on-read message with a video of up to 16 MB and let it burn. Showing the poster alone downloads the whole file.
- **Result:** the complete original stays in memory until two other videos were loaded or the session ends. `scrub_burn` drops the poster, the player and the PDF, but has no way to reach this cache. Again memory only.
- **Checked:** by reading every use of the cache (`src/worker.rs:584-595`, `src/mediathreads.rs`); not by a test.
- **Fix:** a command that makes the worker forget these ids, as closing the viewer does for a PDF, and nothing cached for an answer that comes later. Bead `mtl-vsfb`.

## Info

3. **Admin changes that give power away with one confirming click.** `src/admin/mod.rs` says such changes ask for a typed word. These do not: a delegated administrator role such as System manager or User manager (`Act::SetRole` in `src/admin/actions.rs`; only System admin asks for the username), team admin (`Act::TeamAdmin`), and a bot's new owner (`owner_question`, `src/admin/accounts_ui.rs:355`). Removing the brand image (`src/admin/brand.rs:113`) says "this cannot be undone" and asks for no word either. Each question names the server, the object and the effect. For the bot's owner this is a recorded decision (`docs/decisions.md`, mtl-b37.27). Either add the word or correct the rule's text. No bead: an owner's choice, not a hole.
4. **A form's text area marked as a password is an ordinary field** (`src/forms.rs:229`): it is shown in clear and sent with a refresh, although the note under such forms says "except passwords" (`src/forms_ui.rs:196`). Only the integration's author can make one, and it is the integration that gets the text anyway. No bead.
5. **`tools/attach-release.sh` uploads every file in the folder** (`"$dir"/*`) but checks only those named in the checksum file. A stray file would reach the draft release unchecked. The workflows fill the folder themselves, and the app installs only what the signed manifest names. No bead.
6. **On Windows the formula helper still has no sandbox**, as audit 8 said; open as `mtl-2aon`.

## What held up

- **Tokens and hosts:** a permalink matches a server only by exact origin. A link to another listed server is asked about first, and that server is asked with its own token. `mattermost://` is never handed to the system. Requests follow no redirects, and pictures from other sites are loaded without a token.
- **TLS:** requests, updates and the live connection all use the system's verifier; no root list is left in `Cargo.lock`. A test makes certificates on the spot and shows that a self-signed one and one for another host are refused before a byte is sent. There is no switch to turn checking off. A company gateway works only if its root is installed in the system, and it then sees everything: that is the system's choice.
- **Updates:** signature first, then a version newer than this one and a manifest no older than the last seen. The file is hashed again just before use, and the installer is started from the system folder. A failed MSI update puts the old version back. Every action in the workflows is pinned to a commit, and downloaded build tools by checksum.
- **File saves:** names are cleaned, existing files are not overwritten, a cancelled save leaves nothing. Three low findings from its own review are open (`mtl-tyze`).
- **Burn-on-read text:** every path to the disk and to the server's drafts goes through one rule; the known trade-offs are `mtl-c0gk` and `mtl-lxop`. New ways in (around a message, newer, thread pages, search) are sealed too. Large burn-on-read files are refused rather than spooled.
- **Integration forms:** they are sent only to the user's own server, only for a trigger the user started, and at most three deep. Passwords and files never go into a refresh or a search. A form cannot take a key press meant for the message box.
- **Helpers:** the sandbox is in place and checked before input is read (macOS; Linux with Landlock and seccomp); inherited files are closed; memory, processor time, file size and process count are limited; the app checks every answer. This closes audit 8's findings 1 and 2 (`mtl-dghe`, `mtl-30fx`). A PDF's text is cleaned and bounded. The spool file for large media has no name and is read-only for the helper.
- **Pictures:** sides, memory and frames are capped, and only one large picture is decoded at a time. The known gap for progressive JPEGs outside thumbnails is in `mtl-g0d9`.
- **Sign-in window (Linux), read in full:** only this sign-in's answer from the server's own origin ends it; no downloads, new windows, permissions or full screen; the title names the host by its end.
- **Admin console:** ids are checked before they go into a path, objects are read again before a write, secrets are dropped with their page, exports are readable by the owner only.
- **Bounds:** worker pools, queues, notification threads, preference and channel lists, and held messages all have limits. The exception that is known is `mtl-hxf4`.
- **Links in names and hosts:** words that mix look-alike letters are marked; hosts are cut at the start, never at the end.
- **`unsafe`:** still forbidden in the app. New since audit 8: three small Windows calls in `taskbar-badge` (idle time and two settings; sizes and lifetimes are right), and the code that closes files and sets limits in the helpers.
- **New dependencies:** jiff, jiff-core, jiff-static, jiff-tzdb (MIT or Unlicense), landlock (MIT or Apache-2.0), seccompiler (Apache-2.0 or BSD-3-Clause): all fit GPL-3.0-or-later. Time zone names from the server are looked up only in the built-in rules, so they never lead to a file. The LGPL protocol files on Linux are named in the notices; the review is `mtl-zn3a`.
- **`vendor/ratex-parser`:** compared with the published 0.1.16 line by line. The changes only tighten limits or remove quadratic loops.

## Earlier findings
Closed since audit 8: `mtl-dghe`, `mtl-30fx`, `mtl-zina`, `mtl-dgup`, `mtl-oh3`, `mtl-6s1f`, `mtl-82u0`. Still open: `mtl-2a45` (signing secrets), which matters before a release.

## Not checked
- **Not run:** nothing on Windows or Linux, so what is said about their sandboxes, installers and system calls comes from reading. No Mattermost server, no app window, no real keychain. The server's source was not consulted again.
- **Not read in source:** `hayro` (its crates forbid `unsafe`, except `hayro-syntax`), RaTeX's layout crate, jiff, landlock, seccompiler, FFmpeg, WebKitGTK and the picture decoders in `image`.
- **Read only as changes, not as whole files:** most of `src/`, among them `linkguard.rs`, `markdown.rs`, `security.rs`, `sso.rs` (unchanged) and `extlink.rs` (unchanged). Test code was mostly skipped, and lines longer than 420 characters were cut in the diffs I read.
- **Read in part:** the drawing part of `src/admin/schemes.rs` and `hooks_ui.rs`, the bot form in `accounts_ui.rs`, the end of `tools/third-party-notices.sh`.
- **Not read:** `src/demo.rs`, `src/perfbench.rs`, `src/testserver` tests, `THIRD-PARTY-NOTICES.md`, `assets/`, and the specs.
- No fuzzing was done in this round.
