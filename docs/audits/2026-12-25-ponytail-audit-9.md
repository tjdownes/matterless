# Ponytail audit 9, 2026-12-25

Read-only audit of `next` at `f8b0820`, focused on what merged since audit 8 (base `8da3ab1`; 261 files, +35,062 / -15,003): updater, admin batch B, video, OS integration, drafts sync, `jiff`, people and teams, server tests, links, forms and search, viewer, live notifications. Special attention to damage from ten branches merged by hand. Findings come from reading code and its callers. Paths are relative to the repository root.

What this repo does: matterless is a native desktop client for Mattermost chat servers, one person per running app. Load assumed: one user, a few servers, a large account and a server that may send hostile data.

## Measurements

`tools/check-docs.sh` passes. `cargo clippy --all-targets --workspace` with `cognitive_complexity` and `too_many_lines` switched on reports only size and complexity. `cargo test` was not run.

| | Audit 8 base | Now |
|---|---|---|
| Rust lines, all / without tests | 83,806 / 60,821 | 101,783 / 71,003 (+17% without tests) |
| Functions over 100 lines (same script on both) | 35, 5,647 lines in all | 36, 5,930 lines in all |
| Files over 1,500 lines, all / without tests | 4 / 2 | 7 / 3 |

The function count uses one script on both commits. Audit 8 listed only nine functions; it was a selection, not a full list. Clippy counts slightly differently and gives 39 today; it was not run on the base. The line totals include blank lines, comments and every project crate; `tools/stats.sh` counts 100,555 in 184 files.

**Files over 1,500 lines** (all / without tests):

| File | Now | Audit 8 base |
|---|---|---|
| `src/main.rs` | 4,301 / **3,304** | 4,306 / 3,398 |
| `src/api.rs` | 3,598 / **2,543** | 2,864 / 2,159 |
| `src/draftsync.rs` | 2,575 / 999 | 978 / 512 |
| `src/worker.rs` | 2,115 / **1,522** | 1,383 / 1,220 |
| `src/categories.rs` | 1,840 / 1,277 | 1,839 / 1,276 |
| `src/teamdlg.rs` | 1,663 / 1,139 | 1,474 / 1,024 |
| `src/channels.rs` | 1,524 / 1,063 | 1,520 / 1,059 |

**Functions over 100 lines** (clippy's count today; in brackets audit 8's number, where it gave one):

- `worker.rs` `handle` 779 (809)
- `channels.rs` `chans_ui` 295 (301), `details.rs` `details_ui` 279 (296), `main.rs` `with_config` 246 (243), `post_view.rs` `draw_post` 218 (229), `dm.rs` `dm_ui` 205, `icons.rs` `paint` 203
- `ui_center.rs` `center_panel` 198, `picker.rs` `show_picker` 196, `security.rs` `page` 196 (198), `ui_thread.rs` `thread_panel` 167, `ui_center.rs` `channel_header` 164, `main.rs` `sign_out_keeping` 160, `admin/screen.rs` `admin_page` 153 (137), `drain.rs` `drain` 153
- `ui_compose.rs` `compose_panel` 142, `admin/spaces.rs` `section` 132, `teamdlg.rs` `on_team_ans` 131, `threads.rs` `threads_ui` 129, `preview.rs` `show_viewer` 128, `pins.rs` `panel` 126
- `admin/config_ui.rs` `view` 123, `emoji_admin.rs` `show_emoji_manage` 123, `post_view.rs` `draw_files` 123, `draftsync.rs` `draft_sync_tick` 122, `ui_sidebar.rs` `sidebar_foot` 122, `files.rs` `files_ui` 119, `post_view.rs` `quick_bar` 118, `player.rs` `update` 116, `profile.rs` `card_ui` 115, `categories.rs` `cats_sidebar` 114, `drafts.rs` `sync_drafts` 114
- `video-helper` `play_main` 109, `main.rs` `on_posted` 107, `forward.rs` `show_post_dlg` 106, `api.rs` `post_change_event` 105, `admin/schemes.rs` `view` 104 (109), `admin/list.rs` `table` 102 (119), `draftsync.rs` `take_remote` 101

New over the budget by the script: `draft_sync_tick`, `sync_drafts`, `post_change_event`, `take_remote`. Back under it: `members_ui`, `admin/actions.rs` `section`, `interact_ui`.

**Cognitive complexity over 25, without tests:** `api.rs` `post_change_event` 41, `security.rs` `page` 39, a closure in `details.rs` (`:605`) 30, `main.rs` `on_posted` 29, `admin_page` 28, `main.rs` `drain_attach` 28, `player.rs` `update` 28, `take_remote` 26, `ui_apply.rs` `apply_post_actions` and `apply_acts` 26, `ui_frame.rs` `shortcuts` 26.

## Should fix (P2)

No P1: no wrong behaviour with data loss was found.

**1. Sign-out resets about 130 fields by hand; a server switch already does it better** (mtl-zisg; `src/main.rs:1183`, `src/servers.rs:446`)
- **What:** two paths do one job. The switch builds a fresh `App` and carries a short list over. Sign-out clears field by field, and about 80 of the 224 fields are not in its list.
- **Problem:** the riskiest of those were followed (team order, sign-in boxes, counted replies, last notification times, the thread-setting change); none leaks today. The next forgotten field shows one account's data to the next one.
- **Fix:** one "fresh session" function for both. Also one `stash_box()` for the block written twice in `drop_team_view` (`main.rs:1771`) and `open_channel_at` (`:2003`).
- **If skipped:** each new feature is a chance to forget a line. About -100 lines.

**2. The PDF helper's memory cap still ignores the cost of each block** (mtl-6s69; `pdf-helper/src/main.rs:52`, `latex-helper/src/limits.rs:43`)
- **What:** mtl-ghgr was closed, but its note says this part was left until the sandbox branch had merged. It has merged.
- **Problem:** many tiny blocks take more than the 768 MB the help promises (`docs/help.md:347`). On macOS only the app's 1 GiB watch is behind it.
- **Fix:** one counting allocator in a file both helpers use, as they already share `sandbox.rs`. About -30 lines of unsafe code.

**3. Drafts: the decision what to send is buried in a 122-line function** (mtl-jf8r; `src/draftsync.rs:824`, `:616`)
- **What:** the file doubled without tests. The loop at `:889` combines seven booleans to decide what is written to or deleted from the server. Keys are strings (`c:…`, `t:…`), built and parsed throughout.
- **Problem:** this is the code that can lose somebody's text, and the rule can only be tested through the whole app.
- **Fix:** a pure `decide()` with a table test, and a small key type.

**4. `api.rs` writes the same request by hand** (mtl-glhg)
- **What:** five requests (`:955`, `:1864`, `:1869`, `:1876`, `:1885`) repeat what `call()` (`:1895`) does. The picture upload is written twice (`:1661`, `:1712`), the bounded picture download four times (`:1633`, `:1682`, `:1733`, `:1739`), the people search three times (`:1190`).
- **Problem:** the file grew by 384 lines to 2,543, and more places than needed handle the token.
- **Fix:** use `call()`, one upload, one download; then move the WebSocket and media parts to `src/api/`. About -40 lines before the move.

**5. Documents contradict each other** (mtl-9ubz)
- `docs/help.md:722` says PDF pages are not supported outside macOS; `:345` and `README.md:98` say Linux works, which is right.
- `specs/073-*/parity-matrix.md:247` says several servers were not run against a real server; `docs/testing.md:47-51` lists those tests.
- `specs/060-*/parity-matrix.md`: `:81` knows only switching; `:48` says draft attachments are not shared, `specs/073-*:31` says they are; `:118` says signing everyone out was not run, `docs/testing.md:90` says once by hand.
- `specs/069-*/parity-matrix.md`: `:46` calls drafts local only; `:67` waits for `.7`, which `:39` calls built.
- `README.md`: `src/dates.rs` is missing from the layout table, and the numbers are from `79e3bee` (84,018 lines, 933 commits; now 100,555 and 1,187).

**6. The work that waited for the merge queue is due** (existing beads; not changed by this audit)
- **mtl-kink** says "once the queue is merged"; it is. `chan_rev` can go: `channels` already has a change counter (`self.channels.stamp()`, used in `src/sidebar.rs:291`), so the hand-kept one in `permalink.rs:534`, `dm.rs:201` and `drain_posts.rs:161`, `:301` can be forgotten.
- **mtl-8uld**, a cheap first step: twelve Admin arms (`src/worker.rs:870-919`) are the same three lines with other names, and most `bg` arms write their event twice, once for failure. One macro that takes the event once shortens `handle` before it is split.
- **mtl-zmt.7** is partly done: search is in `src/search.rs`; `switcher_ui` is still at `src/main.rs:2074`.

## Nice to have (P3)

**7. HTTP status read from the start of an error text** in about 25 places, such as `src/worker.rs:1067`, `src/history.rs:75`, `src/admin/mod.rs:239` (mtl-1gch). New wording would silently change behaviour. One `api::status()` with a test.

**8. Small helpers written twice** (mtl-97du). Two accent tables (`src/channels.rs:15`, `src/savedlist.rs:22`): the first lacks Vietnamese, so by reading a channel "Việt Nam" gets the web name `vi-t-nam`. Three copies of "one line of text" (`src/forms.rs:135`, `src/post_view.rs:517`, `src/cards.rs:88`) beside `text::one_line`. Two ideas of a word character (`src/notify.rs:137`, `src/searchq.rs:145`). Three link builders with the same check (`src/permalink.rs:28-40`). About -45 lines.

**9. Demo code in release builds** (mtl-qalr; `src/pdf_view.rs:79`, `src/pdf.rs:193`, `src/priority.rs:560`). Never active there; three missing `cfg` lines.

**10. The same Admin list tests three times** (mtl-iie6; `src/admin/users.rs:459`, `teams.rs:316`, `channels.rs:279`). Share the request numbering, test it once. About -70 lines, when one of them is next changed.

## Looked at and kept

- **`video::run_once` and `src/helper.rs`:** one process per file against one that lives on; as audit 8 found, not a duplicate.
- **Forms:** `forms.rs` (rules), `forms_ui.rs` (drawing), `interact.rs` (state) is a clear split with limits.
- **`around.rs`, `osprefs.rs`, `dates.rs`, `search.rs`, `merge3.rs` as separate files; `demo_off.rs`; the shared helper sandbox.** Small, or pure and tested.
- **The first half of `update_install.rs`:** each check has its reason, and the old copy stays until the new one has started.
- **`icons.rs` `paint`:** one match arm per icon; splitting it helps nobody.
- **Dead code:** the workspace lints catch it. A search by name found no unused function.
- **`shortcut:` comments:** all listed; none was found whose upgrade condition is met. Not each was checked against measurements.
- **Tests:** a script listed those of 1,773 tests without an assertion in their own body. They are printed benchmarks, helpers' child processes, tests that assert in a shared function, and a few "it draws without a panic" tests, such as `update_ui.rs:402`. The list was sampled, not read in full.

**Verdict:** the merges did little damage: no lost code path and no dead module was found. The cost is size: a sixth more code without tests, most visibly in `api.rs`, `worker.rs` and the drafts. Do 2 first (small, security), then 1 and 3.

**Lean:** about -285 lines, -0 dependencies possible.

## Not read

- **Read only in part or by search:** `main.rs`, `worker.rs`, `api.rs`, `teamdlg.rs`, `teams.rs`, `pdf_view.rs`, `servers.rs`, `update_install.rs`, `post_view.rs`, `draftsync.rs` before line 600, and most test code.
- **Not read:** most of `src/admin/` (brand, charts, checks, system roles, reports, spaces, the settings pages), `servers_live.rs`, `update.rs`, `update_download.rs`, `update_ui.rs`, `update-core/`, `update-tool/`, `away.rs`, `launcher.rs`, `tray.rs`, `instance.rs`, `teamadd.rs`, `profile.rs`, `details.rs`, `categories.rs`, the body of `merge3.rs`, `drafts.rs`, `latex.rs`, `pdf_text.rs`, `video.rs`, `player.rs`, `audio.rs`, `mediathreads.rs`, most of `video-helper/`, `scheduled.rs`, `bookmarks.rs`, `rowmenu.rs`, both `testserver.rs`, `vendor/`, packaging scripts and workflows. They were covered only by the size, name and duplicate searches.
- **Documents:** help, changelog and decisions were searched for contradictions, not read line by line; rows marked `have` were not rechecked against the code.
- **Not run:** the app, any server, Windows, Linux, `cargo test`, release builds. Security and performance have their own audits.
