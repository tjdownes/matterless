# Performance audit 12: `next` at ea36134 (Files window follow-ups, offline follow-ups, fix batch, refactor)

**No P1, no P2. Three new P3s.** Three of audit 11's four findings are fixed, and so are the four older ones it measured again (channel list, missed summary, status emoji, first read of drafts). Frame times did not move. The binary is 26.8 MB, 66 KB more than at audit 11.

**Method:** release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, same Mac as audit 11.
- Scope: 134387f..ea36134 (`origin/next`).
- The README's `perf_*` set ran 3 times, the other `perf_*` tests once (`perf_memory` 3 times). The base was not built again: comparisons are with audit 11's numbers.
- Load (1 minute) 1.1-1.6 while measuring; other audits were at work on this Mac.
- Temporary tests (Files window with 5,000 files added page by page, burn on read off and on; a server switch with 50 saved channels and a deletion waiting) were run and then removed. Source files are unchanged.

## Findings

**1. P3, by reading: after burn on read comes on, only 200 listed files are ever asked about** (`files.rs:999` `check_posts`, `POSTS_ASKED`)
- `check_listed_posts` locks every listed file whose message is not held, asks for 200 message ids, and `on_post_kinds` does not ask for the rest. They stay at "checking…" with no "Check again" (that shows only after an error) until another page loads or the window is opened again. It fails closed: nothing is exposed.
- Needs the feature to turn on while the window lists more than 200 such files.
- Smallest fix: send one `Cmd::PostKinds` for each chunk of 200 (`ids.chunks(POSTS_ASKED)`) instead of the first chunk only. Do not simply call `check_posts` again from the answer: ids the server leaves out would be asked for without end.

**2. P3: the same check searches all loaded messages once for every file** (`files.rs:991`)
- 5,000 listed files: 3.3-3.8 ms with 500 posts loaded, **39-40 ms with 10,000** (once, on the window's thread). The synthetic ids share their first characters, so real ids should compare faster.
- A page of 50 as it arrives costs 0.06-0.6 ms with 10,000 posts, which is fine. Only the all-at-once path of finding 1 passes 16 ms, far beyond the large state, so P3.
- Smallest fix: when `new.len()` is large, build a `HashMap<&str, &Post>` of the loaded posts first.

**3. P3, by reading, Linux: the close button can wait 1 s for each tray icon cut off earlier** (`tray.rs:83` `icon_answers`)
- It now pings every name of this process until one answers, each for at most 1 s, on the window's thread. The comment at `tray.rs:187` says two questions. It matters only after connections were cut (RUSTSEC-2026-0724) and if the dead names stay on the bus.
- Smallest fix: ping the newest name first, if the names' numbers give the order; otherwise say so in the comment.

## Audit 11's findings

| Finding | Then | Now |
|---|---|---|
| 1. P2: a server switch worked on the saved files on the window's thread | 5.8 / 10.6 / 19.0 ms (150 / 2,000 / 5,000 characters, 50 channels) | **Fixed**: 0.02 ms (max 0.05); the work (5.5 / 11 / 18 ms) is on its own thread, and quit still waits for it |
| 2. P3: 16 pictures of 1,024 px for the file browser | 40-80 MB | **Fixed**: decoded at 384 px, 80 kept (47 MB at most, dropped with the window); the list uses the server's thumbnail |
| 3. P3: pictures scrolled past were downloaded first | - | **Fixed**: 4 on their way at most, asked only while drawn |
| 4. P3: one deleted message reads all saved channels (`offline.rs` `change`) | 5.7-19 ms in the background | Unchanged, marked `shortcut:` |

| Older finding | Audit 11 | Now |
|---|---|---|
| Channel list read again, 3,500 / 5,000 / 10,000 (mtl-i4nh) | 8.3 / 16.9 / 68 ms | **0.43 / 0.57 / 1.15 ms** |
| Missed summary, 3,500 / 8,500 (mtl-sgdn) | 4.7 / 32 ms | **0.12 / 0.33 ms** |
| Status emoji, 500 DMs, screen reader (mtl-2lzq) | 501 commands | **19** |
| First read of 500 drafts of 16,000 (mtl-ttip) | 16.4-19.2 ms | **12.5-14.8 ms** |
| Table entries (mtl-8c3w) | 201 / 291 | 201 / 291 |
| Member pages all read again every 3 s (mtl-ifoo) | by reading | **Fixed**: 3 s for each page loaded |

`perf_drafts` with 100 drafts of 262,000 characters (none taken) still takes 24-25 ms once, as at audit 10 (24.3).

## New work since audit 11

| Work | Cost |
|---|---|
| Files window, 5,000 rows, over 500 / 10,000 posts, steady (burn off or on, 4,750 locked) | 0.28-0.34 / 0.54-0.56 ms (window closed: 0.20-0.27 / 0.45) |
| Adding a page of 50 (sort, lock check), median / last page | 0.06-0.48 / 0.13-0.63 ms |
| Server search | one request after 0.4 s without typing, from 2 characters, one at a time |
| Burn check (servers with the feature) | at most one `POST /posts/ids` per page, up to 200 ids, on the pool |
| Tile pictures | 4 requests in flight at most |
| Member list reload (channel details) | one reload per 3 s for each page loaded, so at most one request per 3 s on average |
| Lost channel on a server that is not on screen | one job per server on the pool; no new connection or poll |
| Tray "Settings" item | a flag read in `tray_tick`; no timer |

## Other benchmarks

| Case | Audit 11 | Now |
|---|---|---|
| Steady frame, 500 / 10,000 posts | 0.19-0.20 / 0.45 | 0.19-0.20 / 0.44-0.45 |
| Window drag, 10,000 posts, median / worst | 1.23 / 2.23-2.28 | 1.21-1.23 / 2.20-2.23 |
| Cold first frame, 10,000 posts | 5.6-5.8 | 5.5-5.6 |
| Sidebar, 3,500 channels | 0.23 / 0.21 | 0.23 / 0.21-0.22 |
| Screen reader, 500 / 1,999 posts | 1.21-1.27 / 2.51-2.93 | 1.19 / 2.47 |
| Tables 20 x 15, scrolling, median / worst | 5.9-7.2 | 5.8-5.9 / 7.5 |
| Offline copy: take / write / read | 0.02-0.10 / 0.8-2.8 / 0.25-0.54 | 0.01 / 0.79 / 0.22 (one size) |
| Channel switch / 10 idle minutes | 5 / 9 requests | 5 / 9 |
| Sidebar, 500 DMs, 300 s idle | 4 requests | 4 |
| Commands after a reconnect | 14 | 14 |
| Memory, 10,000 posts, run alone | 44-45 MB | 45 MB |
| `App::new` / first sign-in frame / large first frame | 0.2 / 0.6 / 3.5 | 0.2 / 0.6 / 3.3-3.4 |

Demo scenes: only the splash asks for continuous repaints.

## Binary

| Release files (stripped, macOS arm64) | Audit 11 | Now |
|---|---|---|
| matterless | 26,762,928 | **26,829,072** |
| matterless-pdf | 5,513,872 | 5,513,872 |
| matterless-latex | 2,842,912 | 2,842,912 |
| video-helper | 440,240 | 440,240 |
| matterless-signin | 302,688 | 302,688 |

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in the large state. Over 16 ms only far beyond it: finding 2, and the draft read above |
| Idle asks for no repaint | Met |
| Explicit bounds | Met: tiles 80 ready plus 4 in flight; failed tiles at most one per listed file (5,000), dropped with the window |
| Binary under 30,000,000 bytes | Met: 26,829,072, 3.17 MB spare |

## Not measured or not read

- The app in a real window: GPU, texture upload, CPU when idle or hidden, real start time.
- A real server: search and `/posts/ids` answer times, picture downloads and decoding, video posters.
- The real keychain, a slow disk, Windows and Linux (finding 3 rests on reading only).
- The frame in which the search box's words change (the filter runs over 5,000 names): audit 11's numbers for a changed filter were not taken again.
- The moved code of the refactor (`navigate.rs`, `drain_posts.rs`, `attach.rs`) beyond the benchmarks above; updater, server tests.
- The budgets for function and file size: left to the Ponytail audit.
