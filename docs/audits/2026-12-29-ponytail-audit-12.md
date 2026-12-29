# Ponytail audit 12, 2026-12-29

Read-only audit of `ea361348` (= `origin/next`), covering `134387ff..HEAD` (110 files, +8,102 / -6,748, much of it moved code). Findings come from reading; nothing was built or run except `tools/check-docs.sh` (passes).

**Verdict:** audit 11's three findings are fixed. One small bug in the new burn-on-read lock of the Files window, one untried server path, and a few document and size points. No dead code was found by searching (clippy was not run).

## Findings

**1. More than 200 unchecked messages: the rest stay "checking…"** (P3, bug; `src/files.rs:999`)
- `check_posts` takes `POSTS_ASKED` (200) ids and sends one request. `on_post_kinds` (`:1014`) does not ask for the rest, and "Check again" shows only after an error.
- Reached when burn on read comes on while the window already lists files of more than 200 messages not held here (`check_listed_posts`). A later page would pick them up; with no more pages they stay locked until the window is reopened.
- Smallest change: replace `take` with one `Cmd::PostKinds` per `ids.chunks(POSTS_ASKED)`. Do not call `check_posts` again from `on_post_kinds`: messages the server leaves out would be asked for without end. Add a test with 201 messages.

**2. The Files window's server search and message check never ran against a server** (P3, test; `src/files.rs:53`, `src/api.rs:865`)
- `word*` terms and `POST /posts/ids` decide what is found and what gets unlocked. `src/testserver.rs:395-420` calls `channel_files` with `""` only, and nothing there calls `posts_by_ids`. The 073 matrix says so for the search.
- Smallest change: in that same test, one search with a word prefix and one `posts_by_ids` of a known post.

**3. CHANGELOG Unreleased lists fixes to features nobody has had yet** (P3, docs; `CHANGELOG.md:7-22`)
- Lines for the offline copy (dropped channels, webhook note, hard link) and the Files window (own pictures, video, server search, burn lock, save buttons) stand as separate entries above the two entries that introduce those features. Read from 0.6.0 they look like fixes to released behaviour.
- Smallest change: fold them into "Reading offline" and "The Files window is a file browser" (drop the hard-link line), put new features first, and leave the bead ids and timings of the speed lines to `docs/changelog-detail.md`.

**4. `src/files/browser.rs` is past the file budget** (P3; 1,641 lines, 772 of them tests from line 870)
- Audit 11 said to move the tests out when it next grows. It did.
- Smallest change: move `mod tests` to `src/files/browser/tests.rs`. `src/offline_ui.rs` (1,492) is next.

**5. Small stale or misplaced text** (P4)
- `docs/dev-screenshots.md:44`: the headless sidebar test is in `src/tests.rs` now, not `src/main.rs`.
- `docs/decisions.md:424`, last sentence: a note about `back_at` and `src/missed.rs` sits inside the Windows access-list decision. Delete it.
- `docs/releasing.md:194`: the parenthesis breaks the numbered list. Indent it under step 2.

## Open beads, as they stand

- mtl-bsxl: the moves are done (PR 184); left are `draft_sync_tick` (125 lines) and one struct per box, as its note says. The title no longer says that.
- mtl-a6r9: built. `icon_usable` (`src/tray.rs:160`) itself has no test (only `icon_answers`), and it was not tried on a Linux desktop; an already hidden window is not covered.
- mtl-7bcv: still open; only the testing notes changed.

## Measurements

One script (brace matching, `cfg(test)` items and test files cut off, `vendor/` left out) run on both trees. It does not match audit 11's method (that one gave 117,601 / 73,780 and about 33 long functions at the base), so compare the two columns only.

| | `134387ff` | `ea361348` |
|---|---|---|
| Rust lines, all / without tests | 117,371 / 71,431 | 118,417 / 71,967 |
| Functions over 100 lines (without blank and comment lines) | 32 | 32 |
| Files over 1,500 lines, all / without tests | 7 / 1 | 4 / 0 |
| `shortcut:` comments | 121 | 121 |

`files_ui` (225) is gone from the list; its part `files_apply` is 102 (one job, keep). `main.rs` went from 3,281 lines to 1,458. The four long files: `draftsync/tests.rs`, `files/browser.rs` (finding 4), `perfbench.rs`, `settings.rs` (1,198 without tests).

## Looked at and kept

- Shared helpers: one `sync::lock`, `userdirs::make_private`, `update_core::hex`. The remaining `DirBuilder` uses are recursive, a different job. `src/files.rs:266` still reads the clock by hand; not worth a change alone.
- New source files all carry the SPDX and copyright lines; the README table names `missed.rs`, `navigate.rs`, `sync.rs` and `tests.rs`.
- `missed.rs`, the tile cache (bounded, tested), lost channels on other servers (tested, also without a key), the details reload wait, the status emoji of rows out of view, the worker-arm test, `make-manifest.sh`'s `UPDATE_VERIFY_KEY`.
- Specs 076, 078, 079 and 072, and the help's new passages, agree with the code where compared.

## Not read

- The pure moves (`main.rs` to `tests.rs`, `navigate.rs`, `drain_posts.rs`, `attach.rs`; the four other test modules) were not compared line by line.
- `src/player.rs`, `preview.rs`, `video.rs`, `drafts`-related one-liners, the changes under `src/testserver/` and `src/admin/testserver/`, `tools/testserver/`, and the bodies of most new tests.
- Not run: the app, cargo, clippy, any server. No Windows or Linux check.
