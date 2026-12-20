# Security audit 2, 2026-12-21

Branch `chore/audit-security-2`, cut from `next` at e99011c (96 commits and about 14,000 added lines after the first audit's base c947df0). Report only: no
source file was changed. It extends [2026-12-20-security-audit.md](2026-12-20-security-audit.md) (the 23 earlier findings are re-checked in the status
table) and reads the code added since.

**Result in one line:** no Critical and no High finding. The new riskiest feature, burn-on-read, is carefully built: text is removed from every list a post
can arrive in, the clock is local and never longer than the server's own configured time, and every alert and cache is scrubbed. What is left is
1 Medium, 4 Low and 4 Info items, plus the first-audit items that are still open. `cargo audit` finds **0 vulnerabilities** (5 "unmaintained" warnings).
`cargo deny` finds **no licence problem** that matters (one crate family under WTFPL, in the video helper only).

## Threat model delta

Same table as the first audit (hostile server and users, hostile links and files, other local programs, the user). New surface since then:

| New thing | Who controls it | What could go wrong |
|---|---|---|
| Burn-on-read (`priority.rs`, `main.rs` seal/scrub) | server answers `reveal`, `expire_at`, the `Date` header; other users send the posts | a text stays readable or reachable after it should have burned; a send that is meant to burn goes out as a normal post |
| Message priority and acknowledgements | server (`config/client`, `post_acknowledgement_*` events) | unbounded lists, wrong label |
| Row menus, close conversation, DM limit (`rowmenu.rs`) | server preferences and live `preference*` events | state that a hostile server can grow or flip, writes to my preferences |
| Direct Messages window (`dm.rs`) | server's people search answer | odd ids and names into requests and the sidebar |
| Start-up state machine (`boot.rs`, worker attempt numbers, `Abandon`) | timing of the server | an old sign-in's answers applied to a new one; a session left running |
| Demo mode and screenshot harness (`demo.rs`) | the process environment of whoever starts the app | files written, config and keychain switched off |
| Dialog kit (`dialog.rs`, `kit.rs`) | text from the server shown in titles and confirm words | tricking the user with a confirm; Enter or backdrop confirming by accident |
| Paged thread fetch, bounded event queue (`api.rs`, `worker.rs`) | a server that misbehaves in paging | loops, memory, a blocked worker |
| Vendored `egui_commonmark_backend` | a copy that no longer receives upstream fixes | a missed fix |
| New direct dependency `libc` | none | none: already in the tree (MIT OR Apache-2.0) |

## Method

- Read in full: `priority.rs`, `boot.rs` (production part), `rowcache.rs`, the burn/seal/reveal code in `main.rs` (`seal_event`, `drop_post`, `sweep_burns`, `start_burn`,
  `scrub_burn`, `Evt::Revealed`, the send path), `dm.rs` lines 1-300, `rowmenu.rs` lines 1-530, `dialog.rs` frame and discard guard, `linkguard.rs`, `admin/confirm.rs`
  (production), `extlink.rs` and `url-handler`, `demo.rs` lines 1-230 plus the `main()` wiring, the vendored backend (a `diff -ru` against the registry copy).
- Read as diffs against c947df0: `api.rs`, `worker.rs`, `files.rs`, `attach.rs`, `store.rs`, `markdown.rs`, `notify.rs`, `embeds.rs`, `posts.rs`, `permalink.rs`, `serverprefs.rs`,
  `composer.rs`, `categories.rs`, `channels.rs`, `details.rs`, `profile.rs`, `teams.rs`, `threads.rs`, `pins.rs`, `settings.rs`, `custom_status.rs`, `Cargo.toml`, `Cargo.lock`.
- Grepped: every `unsafe`, `Command::new`, `env::var`, `eprintln!`, `std::fs` outside tests, every `Cmd::Send`, every user of `p.message` against the seal list, every `Dialog::new` that formats a title.
- Ran `cargo audit` (advisory database of 1,663 entries, 641 crates) and `cargo deny --workspace check advisories licenses bans sources` with a `deny.toml` kept in the
  scratchpad (not committed). Ran `cargo clippy -p matterless` with `unwrap_used`, `expect_used`, `panic`, `string_slice`, `indexing_slicing`: outside tests the only hit that is not
  `serde_json::Value` indexing is `rowmenu.rs:100` (`by_recent[n - 1]`, safe: `n` is one of 10, 15, 20, 40, see `settings.rs:148`), plus a few internal-index sites
  checked by hand (`post_view.rs:471`, `sidebar.rs:210`, `channels.rs:92`, `pins.rs:459-464` guarded by `!rows.is_empty()`).
- Checked docs and the screenshots for personal data: grep over `docs/`, `README.md`, `specs/`, `tools/` for the owner's name, domain, home path, e-mail, IP and token words (only fixtures
  `@example.com`, `tj`, `Team America`); PNG chunks have no text or EXIF; looked at one picture (`dm-dark.png`). All 34 pictures are drawn from `demo.rs` fixtures.
- No network call to the owner's server, no sign-in, nothing installed. (`cargo audit` and `cargo deny` fetched the public advisory database and the crates.io index, as designed.)

## Dependency results

**`cargo audit`:** 0 vulnerabilities. 5 warnings, all "unmaintained", no fix exists:

| Crate | Version | Advisory | Pulled in by |
|---|---|---|---|
| chrono | 0.4.46 | RUSTSEC-2026-0543 | direct (`custom_status.rs`, `attach.rs`, `priority.rs`); also notify-rust |
| ttf-parser | 0.25.1 | RUSTSEC-2026-0192 | egui text stack (`owned_ttf_parser`) |
| zbus_names | 4.3.5 | RUSTSEC-2026-0371 | Linux keyring and notifications only |
| zvariant, zvariant_derive | 5.15.1 | RUSTSEC-2026-0370, -0372 | same (Linux D-Bus), not in the macOS binary |

**`cargo deny check advisories licenses bans sources`** (allow-list: GPL-3.0-or-later and the permissive and weak-copyleft licences that are GPL-3 compatible):
- advisories: the same 5 unmaintained notices, nothing else.
- licences: every crate fits **GPL-3.0-or-later** (one of the options of each OR expression is compatible). Two items to know:
  `ffmpeg-next 9.1.0` and `ffmpeg-sys-next 9.1.1` (video-helper only) are **WTFPL**, which the FSF lists as GPL-compatible; add it to the allow-list.
  `self_cell 1.3.0` is `Apache-2.0 OR GPL-2.0-only`: Apache-2.0 is the option used (GPL-2.0-only alone would not be compatible). The font notices in
  `docs/licence-audit.md` (OFL-1.1, Ubuntu Font Licence on `epaint_default_fonts`) stay a judgement for the owner, as that file says; `deny` accepted them only because I allowed them.
  MPL-2.0 (`cssparser`, `selectors`, `option-ext`...) is file-level copyleft and fine. `r-efi` offers LGPL-2.1-or-later as one option of three (not needed).
- bans: no ban configured; duplicates: **41 crates** exist in two or more versions (most are `windows-*`/`windows_*` target crates and `objc2*`, `bitflags`, `hashbrown`, `thiserror`, `syn`,
  `webpki-roots` 0.26.11 and 1.0.12, `zbus` 5 and 6). One wildcard: the path dependency `url-handler` (no version, harmless).
- sources: all from crates.io, plus the one local path patch (`vendor/egui_commonmark_backend`). No git sources.
- FFmpeg on this Mac (Homebrew 9.1) is built with `--enable-gpl --enable-version3` and x264/x265/openssl. The helper links it dynamically at run time and the bundle does not ship it, so there is no
  redistribution problem today; shipping FFmpeg inside a bundle would need its licence texts and source offer (add to the release checklist).

## Findings, ranked

Counts: Critical 0, High 0, Medium 1, Low 4, Info 4 (9 new). The still-open items of the first audit are in the status table, not repeated here.

### Medium

**1. A burn-on-read message that the server answers as an ordinary post is shown as an ordinary post, with no warning** (`src/main.rs:2930-2933`, `src/priority.rs:175-182`, `src/main.rs:4113-4117`)
- **What this is:** Send puts `"type": "burn_on_read"` in the `POST /posts` body. The app refuses to send when the server's config does not offer burn-on-read (`missing`), good. When the answer
  arrives, `Evt::Posted(p, send_id)` just forgets the send settings (`in_flight_opts.remove`) and shows the post.
- **Problem:** Nothing compares what was asked for with what came back. A server (older build, a flag that is off for this team, a proxy that strips fields, or a hostile server) can ignore the type and
  return a normal post. The user sees a post with no burn mark and a "BURN ON READ" chip that has just disappeared, but no warning. The same holds for priority and acknowledgement.
- **Exploit scenario:** The user sends a password in a burn-on-read message to a colleague. The server answers `type: ""`. The text stays in the channel for good and the user thinks it burns after one read.
- **Fix:** In the `Posted` arm, take the entry out of `in_flight_opts`; if `opts.burn && !priority::is_burn(&p)` (or `opts.prio.level` differs from `p.metadata.priority`), set a status such as
  "The server sent this as a normal message, not burn-on-read" and offer Delete (the existing delete confirm). One test with a plain post answered to a burn send. Bead mtl-p83e.

### Low

**2. Files of an opened burn-on-read message can still be saved or opened, and an opened copy stays on disk for up to a day** (`src/post_view.rs:252` `draw_files`, `src/files.rs:241` `sweep_stale`)
- **What this is:** The text path is guarded everywhere (quick bar, Copy text, quote, pin, save, lists, alerts). The file cards of the same post are not: `draw_files` has no burn test, so Save and Open work.
- **Problem:** Save writes to Downloads (the user's own act); Open writes a copy to the private open folder, which `sweep_stale` removes only when older than 24 hours. After the message burns, the copy remains.
  `scrub_burn` removes in-memory pictures, the viewer and the player only.
- **Exploit scenario:** A user opens a burn message with a PDF and clicks Open. The PDF is still in `…/matterless-open-…/` the next morning.
- **Fix:** For a burn post, hide Save/Open (view only), or keep them but delete the opened file when the post burns (remember the path in `burns`). Bead mtl-v0pi.

**3. Live preference events grow `RowState.closed` without a cap and rewrite `config.json` on every event that changes a setting** (`src/rowmenu.rs:175-183`, `src/rowmenu.rs:460-475`, `src/api.rs:1296-1304`)
- **What this is:** `preferences_changed` events carry at most 100 items each. `adopt_one` inserts every well-formed `direct_channel_show`/`group_channel_show` name into `closed`; the cap `FLAGS_MAX` (5,000)
  is applied only to the full list (`closed_conversations`). `on_prefs_live` calls `save_settings()` whenever the merged settings differ.
- **Exploit scenario:** A hostile server sends events forever with new 26-character names (memory grows), or flips `limit_visible_dms_gms` between 10 and 15 (an atomic file write per event, up to the 4,096 queue).
  Hostile server only; users cannot send these events.
- **Fix:** `if self.closed.len() < FLAGS_MAX` in `adopt_one`; coalesce `save_settings` to at most one write per second (a `dirty` flag, as `recent_dirty` does). Bead mtl-7tir.

**4. The quarantine flag is now set before the rename, but still by a child process with the full environment, and the Office/PDF content check was deferred** (`src/files.rs:180-190`)
- **What this is:** First audit finding 3 is mostly fixed: `save_with` flags the temp file, and `need_flag` (used for Open) refuses and deletes the file when the flag fails. Two parts remain: the flag is set by
  `/usr/bin/xattr` (a script launcher on macOS) started with the app's whole environment, and "PK / %PDF" magic bytes are not checked before opening a `.docx/.xlsx/.pptx/.pdf` (the bead says deferred).
- **Exploit scenario:** (a) a poisoned `PYTHONPATH` or `DYLD_*` variable in the app's launch environment changes what `xattr` runs (same-user only); (b) an old-format Word file named `x.docx` is opened by Word with the flag set,
  so Protected View applies: the remaining risk is small.
- **Fix:** `libc` is a direct dependency now: `libc::setxattr(path, c"com.apple.quarantine", value, ..)` in process, no child. Add the magic-byte check in `can_open`. Bead mtl-mwvm.

**5. Demo and screenshot environment variables work in release builds** (`src/demo.rs:101-115`, `src/demo.rs:158-186`, `src/main.rs:4568`)
- **What this is:** `MATTERLESS_DEMO`, `MATTERLESS_SCREENSHOT` (an absolute `.png` path), `_SCENE`, `_SIZE`, `_HOVER`, `_SCALE`, `MATTERLESS_THEME` are read in every build. Demo mode turns the config and the keychain off, drops
  all commands, and a screenshot run writes a PNG with a temp file and `rename` over the target, then calls `process::exit`.
- **Exploit scenario:** Anything that can set the environment of the app's launch (a login item, a wrapper script, malware running as the user, a crafted `open --env`) can make it overwrite any regular file the user can write
  with a picture, or hide its own use of the app behind fixture data. Not reachable from a web page or the server. On Linux the demo state file `matterless-demo-<pid>.ron` is a predictable name in the shared `/tmp`.
- **Fix:** `#[cfg(any(debug_assertions, feature = "demo"))]` around `Run::from_env` (`tools/screenshots.sh` builds debug). Bead mtl-ljau.

### Info

**6. `chrono` is a direct dependency and is unmaintained** (RUSTSEC-2026-0543). Used for time zones in the status dialog, a file stamp and `parse_http_date`; `time` is already in the tree. No exploit known; plan a replacement or an owner decision to accept (bead mtl-88d6).

**7. The vendored `egui_commonmark_backend` is correct but frozen.** `diff -ru` against registry 0.27.0 shows exactly **one hunk** (the copy button in `elements.rs`, drawn by `ui.put` and `allocate_exact_size`, no I/O, no unsafe).
The lockfile entry has no checksum (path source), so a later edit would not be noticed by `cargo`. Add a note to the release checklist: re-diff after every `egui_commonmark` bump.

**8. Burn-on-read: what cannot be guaranteed.** A reader can still select the text with the mouse and copy it, or take a screenshot; the egui text caches keep glyph layouts for a few frames; the author's own copy (`Burn::Mine`) stays readable.
The app hides the Copy text action for others, but cannot stop selection. Say so in `docs/help.md` ("burn-on-read is a courtesy, not a security boundary"). The server's configured duration is trusted up to a `u32` of seconds
(`priority::Caps::parse`, no upper bound), which is harmless here (the server already sees the text).

**9. Same-user environment switches.** The full list that changes the app's trust behaviour: `MATTERLESS_NO_KEYCHAIN`, `MATTERLESS_TOKEN_FILE`, `MATTERLESS_DEBUG` (prints byte counts and host names only), `MATTERLESS_DEMO` and the screenshot set (finding 5).
None weakens TLS or sends a token elsewhere. Worth one table in `docs/help.md`.

## Status of the 23 findings of the first audit

| # | Finding | Status | Evidence / bead |
|---|---|---|---|
| 1 | Link pictures load directly by default | **open** | default still "load" (`settings.rs:858` asserts it); mtl-cj8 |
| 2 | No dependency check, no CI | **partly done** | `cargo audit` and `cargo deny` now run clean (this report); still no CI, no committed `deny.toml`, FFmpeg version not recorded; mtl-ehk, mtl-a6b |
| 3 | Quarantine flag after the file is in place | **mostly fixed** | flag on the temp file before rename, Open refused on failure (`files.rs save_with`); child process and magic sniff remain: finding 4 here |
| 4 | Symlink swap before upload | **fixed** | `libc::O_NONBLOCK \| O_NOFOLLOW` in `attach.rs read_file`, test with a link |
| 5 | Apple-event URL queue unbounded | **fixed** | one-slot `Inbox`, `offer` drops over `MAX_LEN` (`extlink.rs`, test) |
| 6 | Hostile server: unbounded queue and lookups | **fixed** | `sync_channel(4096)`, typing/status dropped when full (`worker.rs`); lookup batch and `asked` caps (`main.rs`, test `name_lookups_are_bounded`). Side effect: a full queue blocks senders (mtl-hxf4, open) |
| 7 | Card titles skip the disguised-link check | **fixed** | `embeds.rs:165-175` calls `markdown::disguises`; guard cap fails closed |
| 8 | Drafts and searches in clear text; README wrong | **open** | `README.md:113` still says the settings file holds only server and username; mtl-s9j |
| 9 | Video sandbox wider than needed, no rlimits | **open** | profile text unchanged (`video.rs:49-60`); re-read this time, still no escape found; mtl-oh3 |
| 10 | WebSocket ignores the proxy settings | **open** | unchanged; mtl-xf7 |
| 11 | Picture decode peak | **open** | `PICTURE` unchanged; mtl-y4e (note says needs a semaphore or an owner decision) |
| 12 | Shown text with a login (`paypal.com@evil.com`) | **fixed** | `markdown::shows_login`, covers `%40`, full-width and small `@`, `hxxp`, a second word; test |
| 13 | Server error text unbounded | **fixed** | `clean_to(.., ERR_MAX)` in `explain`, login and the image-proxy error; test |
| 14 | No explicit `panic = "unwind"` | **open** | `Cargo.toml` has no `[profile.release]`; mtl-d8x |
| 15 | Ad-hoc signed bundle, no hardened runtime | **open (Info)** | `tools/bundle-macos.sh` unchanged |
| 16 | `mattermost://` can be claimed by another app | **open (Info)** | unchanged |
| 17 | Admin console trusts the server's `roles` | **unchanged** | still read-only: the only calls are `get_value("/users/me")` and `post_value("/roles/names")`; `confirm.rs` is still `#![allow(dead_code)]`; its lines are server text (`Server:`, `Object:`) that must be cleaned when writes arrive |
| 18 | Password not zeroed | **open (Info)** | unchanged |
| 19 | Early upload cannot be taken back | **open (Info)** | unchanged |
| 20 | Left/right marks kept in text | **open (Info)** | unchanged |
| 21 | Notification text from any user | **improved** | burn-on-read posts now give a fixed text (`priority::alert_text`) |
| 22 | Apple-event handler argument types | **open (Info)** | `url-handler/src/lib.rs:38` still `&AnyObject` for both arguments |
| 23 | "never asks for or stores your password" wording | **open (Info)** | `settings.rs:656` unchanged |

## Verified safe (new code)

**Burn-on-read (the highest-risk feature)**
- Every route that carries posts passes `seal_event` before anything else sees it (`main.rs:2427`, first line of the drain loop): channel pages, older pages, thread pages, live posts, own-send echo, edits, permalink resolve, search, pinned and saved lists.
  Test `a_burn_post_is_sealed_on_every_ingest_path_unless_it_is_open_here` lists all of them. Sealing clears message, files, embeds, priority, acks and `expire_at`.
- A post is readable only with a live local deadline (`burns`), made from the server's `expire_at` minus the server's own `Date` clock, never more than the configured duration, and a default of 10 minutes when none is known. The deadline ends at the earlier of a
  monotonic and a wall clock (sleep and clock changes can only shorten it). A wrong local clock cannot extend it. No deadline means sealed again, also after a restart.
- A burned post is remembered (`burned`, 5,000, cleared in bulk: a cleared id would come back only sealed), dropped from every list, its caches, viewer, player and previews are scrubbed, and a screen-reader line says it burned.
- The text never reaches: desktop notifications and screen-reader live lines (`alert_text`), reply quotes and permalink embeds (`embeds.rs:85`), the Saved search haystack (`savedlist.rs:119`), the Threads list (`threads.rs:56`), pins and saved lists (lean tomb), the quick bar (only More remains; Copy text author-only), draft restore (not applicable), the a11y label (`post_view.rs:563`).
- Send never downgrades silently on the way out: `missing()` refuses when the server stops offering burn or priority; a stale in-flight send expires after 60 s; failure paths (`SendFailed`, panic in the worker, no session) give the text and the settings back. Only the final answer check is missing (finding 1).
- `reveal` and `burn` and `ack` build their paths with `safe_id`; `post_burned` events are `safe_id`-checked before they become deletes; acknowledgements are skipped when the user id is unsafe, capped at 500 per post (REST and live), deduplicated.
- Capacity: at most 500 open deadlines, an `act_busy` map with a 30 s lock per post and action.

**Sign-in and restore (`boot.rs`, worker attempt numbers)**
- `Gate::admit` lets only the newest attempt's `Me`, `Teams`, `ResumeFailed` and `Err` through; everything else only while signed in, so late events of a cancelled restore cannot sign the UI in or save a token (`Session` is not an `Attempted` event).
- A cancel bumps the number, `Abandon` stops a session that the worker had already started and leaves the saved token valid (it is not revoked: right, the user only walked away). Each sign-in step has a 10 s timeout. 20 s restore timeout, 10 s loading timeout, tests for the transitions.
- Residual (documented, bead mtl-st1q): a new sign-in waits behind a hung restore for up to three 10 s steps because they share the one worker.

**Preferences and conversations**
- Only the known `(category, name)` pairs are read (7 now, with allowed values only: DM limit 10, 15, 20, 40). `direct_channel_show` and `group_channel_show` names pass `safe_id`; `put_preferences` uses `safe_id(me)` and JSON, never a path built from server text.
  Unconfirmed local changes outrank the server for 60 s and carry write numbers (never reused, also across sign-outs); a late answer of an older write changes nothing (tests).
- Mark category as read: ids `safe_id`-filtered, unique, at most 200, 4 per 150 ms, asks above 20. Close conversation refuses unsafe keys. `dm_link` accepts only `plain` team and user names.
- Direct Messages window: query cleaned and cut to 64 characters, 2 characters minimum, 300 ms pause, answers matched by a sequence number, rows filtered (`safe_id`, not me, active, unique, 50), at most 7 people, `DmDone` ignored unless the window that asked is still open, channel id re-checked.

**Dialogs**
- Backdrop click closes (cancels) unless `keep_on_backdrop`; Esc cancels; Enter confirms nothing on its own (no default-button binding in `dialog.rs`; admin confirm and archive need the typed word on the button's own state, read after the body so the current frame's text counts). A dirty dialog asks "Discard changes?" first.
- Link confirm shows the host (middle-ellipsised to 60, so the tail stays visible) and the first 400 characters of the full address, with Open anyway as a normal (non-default) button. Server names in titles come from fields cleaned at parse (`de_name`).
- Archive word: the channel name, or `ARCHIVE` when it has control or invisible characters (tested for each class).

**Other**
- Paged thread fetch: root kept, newest N kept, dedup by id, stop on a short page, a page with nothing new, or 50 pages; cursor ids pass `safe_id`; each body is limited by the 10 MB read limit. Tests for ignoring servers.
- Live events: bounded queue with low-value drop; preference events keep only three categories and at most 100 items.
- `unsafe` inventory (grep over all crates): **only** `url-handler/src/lib.rs` (the `define_class!` block, `msg_send!` calls, an empty `extern` block, each with a SAFETY note) and `video-helper` (`main.rs:47,122,140,228`, `session.rs:148,325`: struct reads and swscale and `av_max_alloc`).
  The app crate has none outside comments and test strings. No new `unsafe` since the first audit (the `libc` flags are safe constants).
- Sandbox profile (`video.rs:49-60`): re-read in full. `(deny default)`; exec of the helper only; read-only access to `/usr/lib`, `/System/Library`, cryptexes, dyld cache, `/opt/homebrew/{lib,opt,Cellar}` and three root literals; `file-read-metadata` and `sysctl-read`
  without a path filter; one mach service; signal to self. No network, no write, no fork, `env_clear`. Unchanged since the first audit; its limits (finding 9 there) are still open. No escape found.
- Vendored crate: one hunk, no I/O. Demo mode writes nothing else (config and keychain are off per thread; `attach::paste` returns early; the eframe state file is in the temp folder and removed).
- Docs and screenshots: no personal data (see Method). `tools/screenshots.sh`: `set -eu`, a scratch `HOME`, `MATTERLESS_NO_KEYCHAIN`, a timeout, nothing downloaded. `tools/bundle-macos.sh` and `third-party-notices.sh`: no change.
- Clippy `unwrap_used/expect_used/panic`: one hit in production code, `attach.rs:315` (`unwrap_err` on a result built to be an error, as in audit 1); none on a server value.

## Coverage table

| File | Coverage |
|---|---|
| `src/priority.rs` | read fully |
| `src/boot.rs` | read fully (lines 1-200 production; tests skimmed) |
| `src/rowcache.rs` | read fully |
| `src/rowmenu.rs` | read lines 1-530 fully; tests skimmed |
| `src/dm.rs` | read lines 1-300 (rules, state, answers, request building); drawing lines 300-472 skimmed |
| `src/dialog.rs` | read lines 1-200 (frame, backdrop, Esc, discard guard); tests skimmed |
| `src/kit.rs` | skimmed (focus, `middle`, buttons); not read line by line |
| `src/demo.rs` | read lines 1-230 and `main()` wiring; the fixture builders (230-593) skimmed |
| `src/extlink.rs`, `src/linkguard.rs`, `url-handler/src/lib.rs` | read fully |
| `src/admin/*` | read `confirm.rs` production and `mod.rs` calls; `pages.rs` and `perms.rs` unchanged since audit 1 |
| `src/savedlist.rs` | read lines 1-120; the filters 120-287 skimmed |
| `src/main.rs` | read: burn/seal/scrub/reveal/send/drain-gate/boot/main() regions only (about 600 of 5,034 lines); the rest not read |
| `src/worker.rs`, `src/api.rs`, `src/files.rs`, `src/attach.rs`, `src/store.rs`, `src/markdown.rs`, `src/notify.rs`, `src/embeds.rs`, `src/posts.rs`, `src/permalink.rs`, `src/serverprefs.rs`, `src/composer.rs`, `src/commands.rs` | read as full diffs since c947df0 (everything new); unchanged parts rely on audit 1 |
| `src/post_view.rs` | read lines 387-470 and 615-720 (post body, burn branches, quick bar); the rest (moved code) skimmed |
| `src/categories.rs`, `channels.rs`, `details.rs`, `profile.rs`, `teams.rs`, `threads.rs`, `pins.rs`, `settings.rs`, `custom_status.rs`, `notifprefs.rs`, `picker.rs`, `about.rs` | diff grep for requests, files, URLs, indexing and `unsafe`; UI migration hunks **not read** |
| `src/mediathreads.rs`, `src/media.rs`, `src/video.rs`, `src/video_proto.rs`, `video-helper/*` | unchanged since audit 1; sandbox profile and `unsafe` lines re-read |
| `src/jumbo.rs`, `src/text.rs`, `src/linkguard.rs` | unchanged or diff-read; not re-read in full |
| `src/motion.rs`, `src/icons.rs`, `src/widgets.rs`, `src/sidebar.rs`, `src/a11y.rs`, `src/perfbench.rs`, `src/format.rs` | not read (pure drawing, geometry or text edits; clippy indexing list checked) |
| `vendor/egui_commonmark_backend` | `diff -ru` against the registry copy: one hunk |
| `Cargo.toml` (3), `Cargo.lock` | diff-read (new: `libc`, the patch); `cargo audit`, `cargo deny`; licences; sources |
| `tools/bundle-macos.sh`, `tools/screenshots.sh`, `tools/third-party-notices.sh` | read (`bundle` and `notices` unchanged) |
| `docs/screenshots` (34), `docs/design/web-reference.md`, `docs/help.md`, `README.md` | personal-data grep; one picture viewed; README security note read |
| `THIRD-PARTY-NOTICES.md` | not regenerated or compared with this run's `cargo deny list` |

## Questions for the owner

1. Finding 1 (burn-on-read answered as a plain post): is a warning plus a Delete button enough, or should the app delete such a post by itself?
2. May the debug-only demo tools be removed from release builds (finding 5)?
3. Accept `chrono` being unmaintained, or replace it with `time`, which is already in the tree (finding 6)?

## Not checked

- Anything against a live server: how a real Mattermost answers `reveal`, `burn` and a send with `type: burn_on_read` (the API shapes are assumptions listed in `specs/071`). The `Date` header parse is tested only on the three standard forms.
- About 4,400 lines of `main.rs` and the UI-only hunks listed above; `motion.rs`, `icons.rs` and the other drawing files.
- `cargo test` and the `#[ignore]`d TLS test were not run in this audit; THIRD-PARTY-NOTICES.md was not regenerated; the signed bundle was not built.
- Windows and Linux paths (the Linux D-Bus crates are the five advisories' main users, and are not in the macOS binary).
