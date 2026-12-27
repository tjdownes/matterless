# Ponytail audit 10, 2026-12-26

Read-only audit of `next` at `a5bfea04`, the last one before 0.6.0. It covers the code since audit 9 (base `62a74a8a`, pull requests 140 to 157: 208 files, +20,645 / -9,843) and the documents that users of the release read. Findings come from reading code and its callers. Paths are relative to the repository root; line numbers are those of `a5bfea04`.

Load assumed: one user, a few servers, a large account and a server that may send hostile data.

**Verdict:** no bug with data loss was found, and no finding in the code blocks 0.6.0. The documents do block it: the README and the help name the wrong place for four privacy switches and leave out requests to other sites, and the changelog says drafts never reach the server, which has not been true since draft sync.

## Before the release

All of this blocks 0.6.0, except the points marked (can wait).

**1. Where the privacy switches are** (mtl-bk9e). Four switches are in Settings > **Advanced** (`src/settings.rs:1064-1076`), not Display:

| Switch | Wrong in |
|---|---|
| Load link pictures straight from their sites… | `README.md:168`, `docs/help.md:239` (end), `:241` |
| Keep drafts between runs | `docs/help.md:383` |
| Keep recent searches between runs | `docs/help.md:383`, `CHANGELOG.md:141` |
| Sync drafts with the server | `docs/help.md:385`, `CHANGELOG.md:307` |

**2. What the app loads by itself** (mtl-bk9e; `src/embeds.rs:364-395`)
- `README.md:168`: "images written in a message always wait for a click" is untrue for hosts on **Always load pictures from these hosts**. Add that a YouTube card's thumbnail comes straight from `i.ytimg.com` when the server's proxy cannot give it, and that webhook pictures load directly on a server without an image proxy.
- `docs/help.md:239`: the exceptions to "the app loads nothing by itself" lack posts on X (on by default) and webhook pictures.
- `docs/help.md:240`: "Nothing is contacted until you click Play" contradicts the thumbnail two sentences later.
- `docs/help.md:241`: without an image proxy the picture of a card loads directly and without a click by default. The text says both "nothing is fetched until you click it" and "the card stays without a picture".
- `docs/help.md:319`: say "Attached pictures are fetched only from your own server"; delete the last sentence ("never loaded automatically").

**3. `CHANGELOG.md`, Unreleased** (mtl-yvpo)
- **Untrue about privacy:** `:373` "Local only … nothing is sent to or read from the server". Drafts are synced by default (`:307`).
- **Start with a short summary for users.** `manifest.yml` copies the section into `latest.json`, `update-tool` cuts it at 8,000 characters, and the update tooltip shows the first 6 lines (`src/update_ui.rs:235`). The section is 126 KB now, so people who update would read six arbitrary entries.
- **Heading:** `## 0.6.0 (date)`. With a bare `## 0.6.0` the workflow finds no section.
- **Add upgrade notes:** drafts now go to the server by default; previews of X posts are on by default; you now show as online on every listed server, so those servers send you no email notifications (`:239`); who gets notified changed (`:83`); going back to 0.5.0 loses the entries of other servers; an update that starts and then crashes is not undone by itself.
- **Delete or fold entries that a later one replaced** (old, then new): `:311` and `:102`; `:331` and `:122`; `:326` and `:186`; `:351` and `:15`, `:169`; `:365` (chrono-tz) and `:124`; `:237` and `:150`; `:362` and `:306`; `:245` and `:62`; `:63` and `:14`; `:304` and `:10`; `:239` and `:90`; `:346` (theme of the account not read) and `:62`; `:358`, `:360`, `:363` (read-only pages) and `:314`, `:321`.
- **Drop fixes for bugs that no release had**, for example `:28`, `:29`, `:77`, `:95`, `:143` (second half). Confirmed in 0.5.0 by reading its code, so say so: `:30` (custom status with "Don't clear"), `:228` (a 401 from a proxy deleted the saved sign-in). `:32` says so already. The other fixes were not checked against 0.5.0.
- **Near duplicates:** `:81`, `:188` and `:198`.
- **Mark as developer-only:** `:69`, `:70`, `:176`, `:207`, `:220`, `:359`, `:378`.
- **"Not run against a real server"** in `:313` to `:326`: compare with `docs/testing.md`; for `:316` (Security window) and others it is no longer true.
- Six blank lines split the list: `:13`, `:334`, `:366`, `:369`, `:372`, `:377`.
- The reverted macOS permission query has no entry, which is right.

**4. `README.md`, downloads** (mtl-6tah)
- `:48-58`: "There is no prebuilt download yet", "source code only" and "never run on GitHub yet" are untrue. 0.5.0 has been published since 2026-12-21 with a dmg, msi, zip, AppImage, deb, checksums and the source offer. The text also tells readers that such a file "is not from this project". `:77` in the same file says the 0.5.0 installer was used.

**5. `README.md`, the rest** (mtl-6tah)
- `:110`: a time-zone setting is listed as missing; it exists.
- `:145`: notification clicks "are not available" on Windows and Linux; they are (`src/notify.rs:354`): on Windows while the banner is shown. `:103` is right ("not yet tried").
- `:28`, `:77`, `:320` and `docs/help.md:3`: 0.5.0 becomes 0.6.0.
- `:149-161`: numbers. Now 107,852 lines in 211 files, 1,804 tests, 1,371 commits, 77 specs, 691 crates, 25 MB, 34 screenshots; run `tools/stats.sh` again on the release commit.
- Layout table: `src/demo_off.rs` is missing (can wait).

**6. `docs/help.md:698`** (mtl-95fu, can wait): the brand image was run against the test server (`docs/testing.md:130`). The notes at `:662` (charts) and `:664` (Workspace Optimization) are still right.

**7. `docs/releasing.md`** (mtl-aqtd, before someone follows it): finding 4 below.

## Measurements

`tools/check-docs.sh` passes, and the matrix totals are right: 90.8%, 98.9% and 96.9%. Clippy with the two size lints reports nothing but size and complexity. `cargo test` was not run.

| | Audit 9 | Now |
|---|---|---|
| Rust lines, all / without tests | 101,783 / 71,003 | 108,911 / 69,073 |
| Functions over 100 lines (clippy) | 39 | 30, one of them a test |
| Functions over complexity 25 (clippy, without tests) | 11 | 8 |
| Files over 1,500 lines, all / without tests | 7 / 3 | 6 / **1** |
| Binary (`du`) | 25 MB | 25 MB |

The line totals include blank lines, comments and every project crate; `tools/stats.sh` counts 107,852. The code without tests got smaller while features were added.

| File (all / without tests) | Audit 9 | Now |
|---|---|---|
| `src/main.rs` | 4,301 / **3,304** | 3,205 / **2,178** |
| `src/draftsync.rs` | 2,575 / 999 | 2,859 / 1,119 |
| `src/categories.rs` | 1,840 / 1,277 | 1,848 / 1,284 |
| `src/teamdlg.rs` | 1,663 / 1,139 | 1,664 / 1,142 |
| `src/servers.rs` | under 1,500 | 1,611 / 678 |
| `src/settings.rs` | under 1,500 | 1,538 / 1,201 |
| `src/worker.rs` | 2,115 / **1,522** | 1,395 / 778 (and `src/worker/run.rs` 898) |
| `src/api.rs` | 3,598 / **2,543** | 1,397 / 1,397 (and `src/api/`: 1,177 without tests) |
| `src/channels.rs` | 1,524 / 1,063 | 1,131 / 1,131 |

**Functions over 100 lines:** `icons.rs` `paint` 203, `ui_center.rs` `center_panel` 199 and `channel_header` 172, `ui_thread.rs` `thread_panel` 164, `drain.rs` `drain` 153, `ui_compose.rs` `compose_panel` 142, `admin/spaces.rs` `section` 134, `main.rs` `with_config` 133 (was 246), `teamdlg.rs` `on_team_ans` 131, `threads.rs` `threads_ui` 130, `preview.rs` `show_viewer` 129, `post_view.rs` `draw_files` 126, `ui_sidebar.rs` `sidebar_foot` 125, `emoji_admin.rs` `show_emoji_manage` 124, `admin/config_ui.rs` `view` 123, `draftsync.rs` `draft_sync_tick` 123, `files.rs` `files_ui` 120, `drafts.rs` `sync_drafts` 119, `post_view.rs` `quick_bar` 119, `player.rs` `update` 116, `profile.rs` `card_ui` 115, `categories.rs` `cats_sidebar` 114, `api/live.rs` `post_change_event` 112, `admin/list.rs` `table_of` 110, `video-helper` `play_main` 109, `post_view.rs` `draw_post` 109 (was 218), `admin/schemes.rs` `view` 106, `scheduled.rs` `sched_dlg` 106, `ui_rail.rs` `rail` 101, and one test in `servers.rs` 101.

Gone from the list: `handle` (779), `chans_ui` (295), `details_ui` (279), `dm_ui`, `show_picker`, `security.rs` `page`, `sign_out_keeping`, `admin_page`, `pins.rs` `panel`, `on_posted`, `show_post_dlg`, `take_remote`. New: `sched_dlg`, `rail`.

**Complexity over 25, without tests:** `post_change_event` 42, `player.rs` `update` 28; 26 each: `take_remote`, `shortcuts`, `on_posted`, `drain_attach`, `apply_post_actions`, `apply_acts`.

## Findings

Findings 1 to 3 are P1 and block 0.6.0. None of the others does.

**1. Privacy statements that are wrong** (P1, mtl-bk9e). See the list above, points 1 and 2. Someone who wants drafts kept off the server looks in Display and finds no switch.

**2. The changelog is a work log, with untrue entries** (P1, mtl-yvpo). Point 3 above. Entries were added on top and older ones left as they were.

**3. The README denies its own release** (P1, mtl-6tah). Points 4 and 5 above.

**4. `docs/releasing.md` still speaks from before the first release** (P2, mtl-aqtd)
- The introduction says 0.5.0 is done; "before the first tag", "The first run proves", "If the first real run fails" and the example versions are older.
- "Known limits" says Homebrew's FFmpeg is not pinned; "Pinned tools" and `release.yml` pin its version.
- Missing: the heading form, the summary at the top of the notes, and that `manifest.yml` can run only when it is on `main` and has never run (mtl-f5ec).
- The other steps match the workflows.

**5. The summary of missed messages has grown too clever** (P2, mtl-ui5z; `src/notifprefs.rs`)
- **What:** the steps "remember at the drop, compare, carry over" are written twice, in `notify_missed` and `notify_missed_away`. Their state is spread over about 14 fields in four structs.
- **Problem:** two later fixes (mtl-ri2c, mtl-rgbc) repaired cases of connections that drop again. No wrong case was found now, but few people could change this safely.
- **Fix:** one baseline struct, used once for the open team and once for the others, in `src/missed.rs` with pure tests. Not before the release.

**6. Stale notes for developers** (P3, mtl-95fu)
- `docs/decisions.md`: `:119` (replaced by `:322`), `:146` (by `:275`), `:213` (by `:256`). The undo notes at `:56` (`ask_loop`), `:132` (`quit`) and `:271` (`MAX_POSTERS`, now in `src/pics.rs`) point to nothing.
- Status lines of specs 019, 023, 032, 034, 044, 051, 053, 054, 060, 061, 069 and 072 are older than the code. For example, 019 says typing in threads is not built, 034 lacks the picture and local time, 069 calls `.13` to `.16` open, and 072 is a "draft". Specs 046, 056, 070, 071, 074, 076 and 077 have none.
- `specs/073-client-parity/parity-matrix.md:78` says LaTeX was not run against a server; it was.
- `specs/060-admin-console/parity-matrix.md:149-176`: `docs/testing.md` lists runs for these settings pages. Say what was run (refused values) and what was not (saving each).
- `specs/069-left-panel-parity/parity-matrix.md` still names merged branches ("built in feat/…"). Its rows `:32`, `:57`, `:71`, `:90`, `:91`, `:104`, `:114`, `:115`, `:132`, `:136`, `:150` and `:161-168` say "have" with only a spec number as evidence.

**7. `src/draftsync.rs`: what can leave** (P3, mtl-bsxl)
- About 1,740 of 2,859 lines are tests: move them to `src/draftsync/tests.rs`, as `src/api/tests.rs` does. The same helps `main.rs`, `servers.rs`, `categories.rs` and `teamdlg.rs`.
- `draft_sync_tick` (`:945`) fetches, collects and sends: three functions.
- What is known of one box is spread over about 14 maps with the same key. One map of a struct means a new state cannot be forgotten when a box goes.

**8. Each worker command is listed twice** (P3, mtl-85m5; `src/worker.rs:743-775`, `src/worker/run.rs:96` and 12 more). A command added to the first list and forgotten in the second compiles, and panics when used. A script compared both lists: today they match.

**9. The same helper twice** (P3, mtl-8uxv)
- `store::unix_now` (`src/store.rs:109`), `update::now` (`src/update.rs:70`) and `custom_status::now_unix`; milliseconds by hand at `src/priority.rs:661` and `:776`.
- `helper::lock` and `worker::lock`, and about 40 places that write the same out.
- `forget` in `admin/actions.rs` and `admin/spaces.rs`; the same "unsaved" check in `accounts_ui.rs`, `hooks_ui.rs` and `schemes_team.rs`.
- Two limits for files in one message: 5 (`src/main.rs:197`) and 10 for a synced draft (`src/draftsync.rs`). The server takes 10.
- About -60 lines.

**10. Server tests** (P3, mtl-8btg)
- Without `MATTERLESS_TEST_SERVER` they pass, also when asked for with `--ignored`. They should fail.
- `src/testserver/account.rs:175` waits for a condition that is always true.
- "Wait until this text is shown" is written about five times: one `Device::wait_for`.
- No wait without an end was found in the files read.

**11. `shortcut:` notes that are due** (P3, mtl-i5h3). Four are met, one note is out of date, three are possible now; see the ledger.

## Looked at and kept

- **`App::start_over`** (`src/servers.rs:451`): a list of what survives, and a test compares the fields. The right way round: a forgotten field is empty, not someone else's.
- **`crate::userdirs`, `src/wlidle.rs`, `src/osprefs.rs`, `src/switcher.rs`, `src/ui_login.rs`, the first part of `src/a11y.rs`:** small and clear. `clippy.toml` keeps other code away from the system's folders.
- **`src/viewers.rs`:** fine; only the delete question does not belong in it.
- **`HOLD_BACK_WHERE_BURN_IS_OFFERED`:** a constant that is off, so nobody uses it. The owner decides (mtl-c0gk).
- **`src/main.rs`:** already mtl-nspx.
- **Dead and demo code:** the compiler reports unused items; a search by name found no demo code outside its `cfg`.

**Lean:** about -100 lines of code, -0 dependencies possible. Most of what can go is in the documents.

## Known limits: every `shortcut:` comment

113 in the project's own code (`vendor/` left out). **Met** means the condition in the comment has come true. The verdicts come from reading the comments; only those that are not a plain "keep" were followed into the code.

| Place | Verdict |
|---|---|
| `latex-helper/src/limits.rs:102` | keep: not seen yet |
| `src/admin/actions.rs:33` | keep: same limit as `config_ui.rs:6` and `security.rs:8`; needs a widget of our own |
| `src/admin/channels.rs:8` | keep: the server or system gives no better way |
| `src/admin/config.rs:316` | keep: display only |
| `src/admin/config_ui.rs:6` | keep: see `actions.rs:33` |
| `src/admin/env_actions.rs:102` | keep: the server or system gives no better way |
| `src/admin/hooks.rs:14` | keep: a cap well above ordinary use |
| `src/admin/oauth_apps.rs:127` | keep: the server or system gives no better way |
| `src/admin/perms.rs:76` | keep: the server refuses |
| `src/admin/plugins.rs:36` | keep: display only |
| `src/admin/schemes.rs:7` | keep: a cap well above ordinary use |
| `src/admin/schemes.rs:41` | look: editing here loses line breaks without saying so |
| `src/admin/schemes_edit.rs:10` | keep: the server or system gives no better way |
| `src/admin/schemes_team.rs:8` | keep: the server or system gives no better way |
| `src/admin/spaces.rs:9` | **possible now**: people search exists; do it or keep it |
| `src/admin/stats.rs:9` | keep: a cap well above ordinary use |
| `src/admin/teams.rs:8` | keep: the server or system gives no better way |
| `src/api.rs:215` | keep: a missed match only |
| `src/api.rs:749` | keep: only which menu items are drawn; the server decides |
| `src/api.rs:842` | keep: the server or system gives no better way |
| `src/api.rs:925` | keep: the server or system gives no better way |
| `src/api.rs:965` | keep: the server or system gives no better way |
| `src/api/media.rs:16` | keep: `CONNECT` bounds it |
| `src/attach.rs:199` | keep: bounds memory |
| `src/autostart.rs:6` | keep: say it in help if anyone meets it |
| `src/away.rs:8` | keep: narrower since KDE and Sway were added |
| `src/bookmarks.rs:321` | **met**: custom emoji can be drawn now |
| `src/channels.rs:709` | keep: the channel stays in Channels |
| `src/channels.rs:933` | keep: a cap well above ordinary use |
| `src/custom_status.rs:297` | **possible now**: small request for the people on screen |
| `src/dates.rs:5` | keep: 5 minutes |
| `src/dates.rs:7` | keep: limit of the library |
| `src/details.rs:19` | keep: a cap well above ordinary use |
| `src/dm.rs:50` | keep |
| `src/draftsync.rs:163` | keep: 4 MiB; in help |
| `src/draftsync.rs:237` | keep: ask again if such a text ever blocks a switch |
| `src/drain_media.rs:11` | keep: a cap well above ordinary use |
| `src/drain_posts.rs:200` | keep: rare, and heals by itself |
| `src/drain_posts.rs:241` | keep: rare, and heals by itself |
| `src/favorites.rs:64` | keep: 10 s |
| `src/files.rs:244` | keep: the app has no unsafe code by rule |
| `src/files.rs:688` | keep: best effort, in the changelog |
| `src/forward.rs:12` | keep: the server's error is shown |
| `src/highlight.rs:6` | keep: colours only |
| `src/instance.rs:12` | keep: same user only |
| `src/latex.rs:242` | keep |
| `src/latex.rs:294` | keep: display only |
| `src/launcher.rs:14` | keep |
| `src/launcher.rs:29` | keep: old desktops |
| `src/main.rs:1185` | keep: it asks |
| `src/main.rs:1348` | keep: read with `mtl-vsfb`; memory only |
| `src/main.rs:1482` | keep: the server or system gives no better way |
| `src/main.rs:1503` | keep: a cap well above ordinary use |
| `src/main.rs:1551` | keep: a cap well above ordinary use |
| `src/markdown.rs:55` | keep: only which words are links |
| `src/markdown.rs:228` | keep: the link then goes to the proxy address; `SiteURL` would fix it |
| `src/markdown.rs:283` | keep: a cap well above ordinary use |
| `src/massmention.rs:6` | **possible now**: roles are read elsewhere; one question too many |
| `src/massmention.rs:12` | **met**: member events are followed now |
| `src/merge3.rs:13` | keep: words repeat, none are lost |
| `src/merge3.rs:17` | keep: bounds the time of a frame |
| `src/notifprefs.rs:413` | keep; goes into the new struct (mtl-ui5z) |
| `src/notify.rs:272` | keep: one notification too many |
| `src/notify.rs:354` | keep: limit of the library; README must say it (list, 5) |
| `src/notify.rs:415` | keep: tried and reverted |
| `src/osprefs.rs:12` | keep: no unsafe code |
| `src/osprefs.rs:153` | keep: until the next login |
| `src/perfbench.rs:496` | keep: test code |
| `src/perfbench.rs:1138` | keep: test code |
| `src/permalink.rs:652` | keep: rare, and heals by itself |
| `src/pins.rs:272` | keep: rare, and heals by itself |
| `src/priority.rs:736` | keep: a cap well above ordinary use |
| `src/profile.rs:118` | keep: the server or system gives no better way |
| `src/profile.rs:157` | keep: Details can do it |
| `src/recent.rs:6` | **met**: `docs/testing.md:110` shows the list reaching a second device; delete the note |
| `src/rowcache.rs:8` | keep: the anchor hides it |
| `src/rowmenu.rs:146` | **met**: it says to revisit when the list is read again, and it is, after a reconnect |
| `src/scheduled.rs:13` | keep: a cap well above ordinary use |
| `src/scheduled.rs:292` | keep: the server or system gives no better way |
| `src/security.rs:8` | keep: see `actions.rs:33` |
| `src/servers.rs:246` | keep: tried again at the next start |
| `src/servers.rs:459` | keep |
| `src/servers_live.rs:310` | keep: a count can be too low |
| `src/servers_live.rs:333` | keep: the server or system gives no better way |
| `src/settings.rs:367` | keep: see `osprefs.rs:12` |
| `src/social.rs:172` | keep: until a restart |
| `src/spell.rs:24` | keep: longer than any message |
| `src/spell.rs:322` | keep: display only |
| `src/spell.rs:379` | keep: never measured on Windows |
| `src/spell.rs:396` | keep: one language at a time |
| `src/spell.rs:408` | keep: the server or system gives no better way |
| `src/spell.rs:431` | keep: 10 to 30 ms |
| `src/spell.rs:447` | keep: old dictionaries |
| `src/teams.rs:471` | keep: rare, and heals by itself |
| `src/text.rs:52` | keep: help must not promise all look-alikes |
| `src/threads.rs:259` | keep |
| `src/tray.rs:159` | keep: once per click |
| `src/ui_center.rs:28` | keep: the texts are capped |
| `src/ui_center.rs:50` | **met**: member events are followed now |
| `src/update.rs:191` | keep: fails closed |
| `src/update_download.rs:18` | keep |
| `src/update_install.rs:21` | keep: put it in the 0.6.0 notes |
| `src/update_install.rs:326` | keep: the banner says so |
| `src/update_install.rs:344` | keep: same user only; for the security audit |
| `src/update_ui.rs:44` | keep |
| `src/userdirs.rs:30` | keep: test code |
| `src/wlidle.rs:8` | keep: one seat |
| `src/worker.rs:289` | keep: sent again |
| `src/worker.rs:680` | keep: up to 35 s without live events when a server hangs; first to do if seen |
| `src/wsproxy.rs:42` | keep: only the live thread waits |
| `tools/check-deps.sh:7` | keep |
| `video-helper/src/limits.rs:12` | keep: the server or system gives no better way |
| `video-helper/src/main.rs:71` | keep: confined to the helper |

## Not read

- **Only searched or read in part:** `src/api.rs` and `src/api/`, `src/main.rs` after line 330, `src/worker/run.rs` after line 430, `src/servers.rs` after line 640, the second halves of `src/security.rs`, `src/custom_status.rs` and `src/a11y.rs`, `src/embeds.rs`, `src/teamdlg.rs`, `src/settings.rs`, `src/testserver/reading.rs`, `admin.rs` and `security_window.rs`, `src/admin/testserver.rs`.
- **Not read:** the rest of `src/admin/`, `details.rs`, `scheduled.rs`, `dm.rs`, `picker.rs`, `files.rs`, `post_view.rs`, `serverprefs.rs`, `around.rs`, `threads.rs`, `dates.rs`, the forms, the helpers except their size, `vendor/`.
- **Documents:** README, help, the Unreleased section, testing, releasing, decisions and the accessibility list were read in full. The help was compared with the code where a claim looked doubtful, not for every sentence. The matrices were searched, not read row by row. Of the specs only the status lines were read.
- **Changelog completeness:** pull request titles and bead numbers since 0.5.0 were compared with it by script. The beads it does not name looked like tests, reviews and internal work, judged by commit titles only.
- **Not run:** the app, any server, Windows, Linux, `cargo test`, release builds. Security and performance have their own audits.
