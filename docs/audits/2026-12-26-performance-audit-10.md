# Performance audit 10: `next` at a5bfea0 (before the 0.6.0 release)

**Nothing here blocks the release. No P1, one P2, five P3s.** Ordinary frames cost the same as at audit 9 (0.45 ms steady and 5.5 ms cold with 10,000 posts), all four of its findings are fixed or much smaller, and the binary is 26.4 MB, 0.08 MB more.

**Method:** as audit 9. Release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, Apple M5 Max.
- Scope: PRs 141-157 (735ed4b..a5bfea0). PR 158 was merged while this ran and is not covered.
- Base: 735ed4b, audit 9's own commit. Both versions have the same release profile (fat LTO, one codegen unit, stripped), so they compare directly.
- Every `perf_*` benchmark ran 5 times on each version, alternating, from 14:12 to 14:18. Numbers are the median, with the range where it matters.
- Load (1 minute) at the start and end of the runs: 2.3-3.3. The 5 minute average fell from 4.3 to 3.1. Other audits were at work on this Mac, and checks may have run too. The new benchmarks ran 5 times from 14:24 at a load of 3.6-4.2.
- New benchmarks, without a base number: `perf_aligned_tables`, `perf_status_emoji`, `perf_reread`, `perf_large_reader` (`src/perfbench.rs`), `perf_missed_text` (`src/notifprefs.rs`), `perf_details` (`src/details.rs`), `perf_security` (`src/security.rs`).

## Release blockers

None. The P2 needs thousands of channels, and is as old as the base.

## Findings

**1. P2, does not block: reading the channel list again compares every channel with every other** (`drain_posts.rs:160`; mtl-i4nh)

| Channels | One reading, nothing changed (median) |
|---|---|
| 800 | 0.5 ms |
| 3,500 | 8.3 ms (8.1-8.4) |
| 5,000 | 17.0 ms (16.3-17.4) |
| 10,000 | 66 ms (62-69) |

- On the UI thread, after a reconnect and at most every 5 s while channels change.
- By the README's rule (over 16 ms) this would be a P1. It is a P2 because it takes 5,000 channels, six times the budget state. The code was the same at the base.
- Fix: one set of the ids in the new list.

**2. P3: the summary of missed messages looks for each place in a list** (`notifprefs.rs:103`; mtl-sgdn)
- 0.12 ms for 500 channels with something new, 4.9 for 3,500, 34 (33-35) for 8,500. One frame after a reconnect. Audit 9 did not measure it; its own finding in the same path is fixed (below).
- Fix: a set beside the list.

**3. P3: the first read of synced drafts still takes 16 ms for 500 long ones** (`draftsync.rs`, `take_remote`; mtl-ttip)

| Drafts read at once | Audit 8 | Base now | Next now |
|---|---|---|---|
| 50 of 2,000 characters | 0.24 | 1.1 | 0.34 |
| 500 of 2,000 | 2.95 | 11.4 | 4.0 |
| 500 of 4,000 | 4.9 | 21.4 | 10.9 |
| 500 of 16,000 (262 fit) | 8.5 | 75.6 | **16.2** (16.1-16.8) |
| 100 of 262,000 (none fit) | - | 221 | 24.3 |

- The regression is fixed for the most part. One frame per team opened. The audit 8 numbers were taken by audit 9 on 0cca50e, which had other build settings.
- Not profiled. By reading, each text is hashed and copied several times. Fix if it is noticed: hash once, or spread the drafts over several frames.

**4. P3: with a screen reader on, the status emoji of all direct messages are fetched, also out of view** (`categories.rs:1245`; mtl-2lzq)
- 500 people with 500 different custom emoji: 499 pictures asked for at once, against 18 without a screen reader. The limit of 128 textures does not hold then, because all of them count as just drawn. Each picture is asked for once.
- The frame is fine: 0.71 ms, 0.49 without statuses. Fix: ask only for rows in view.

**5. P3: an open details window reads all loaded member pages again, every 3 s in a busy channel** (`details.rs:14` and `:20`; mtl-ifoo; by reading)
- With 5,000 members loaded that is about 26 requests each time, one after the other: up to 8 a second while the window is open and people come and go. The code notes it as a shortcut.
- The UI thread hardly notices: 0.27 ms a frame, 0.3 ms for a reload. Fix: wait longer the more pages are loaded.

**6. P3: the column widths of aligned tables are kept for every table ever shown** (`vendor/egui_commonmark/src/parsers/pulldown.rs`, `AlignedCells::finish`; mtl-8c3w)
- 16 bytes per cell, at most 4.8 KB per table, never trimmed. By the rule, growth without a bound is a P1. It is a P3 because 10,000 of the largest tables would take 48 MB, and egui keeps state for every table anyway (201 entries after scrolling past many, 291 with aligned columns).
- Fix: keep one width per column, and drop those of tables not drawn for a while.

**Fixed here, in the benchmark only:** the "admin console" case of `perf_dialogs` never opened the console (the setting that shows its menu entry is off by default), so it measured the channel behind it, at audit 9 too. Now it opens: 0.7 ms for the first frame, 0.07 steady.

**Audit 9's findings, measured again**

| Finding | Base | Next |
|---|---|---|
| Drafts, 500 x 16,000 (mtl-v0br) | 75.6 | 16.2 (finding 3) |
| Reconnect, 3,500 / 5,000 channels: member list / other teams (mtl-pr1r) | 16.3 / 20.8 | 0.76 / 1.0 |
| PDF search, one answer (mtl-7acs) | 16.3 | 0.2 |
| Messages naming a channel I am not in: first frame / after a new name (mtl-hmae) | 7.0 / 6.5 | 2.5 / 1.3 |

## Benchmarks

Milliseconds unless noted. Differences under about 5% are noise.

| Case | Audit 9 | Base now | Next now |
|---|---|---|---|
| Steady frame, 500 posts | 0.20 | 0.19 | 0.20 |
| Steady frame, 10,000 posts | 0.47 | 0.45 | 0.45 |
| Window drag, 10,000 posts, median / worst | 1.30 / 2.29 | 1.25 / 2.24 | 1.24 / 2.24 |
| Cold first frame, 10,000 posts | 5.6 | 5.5 | 5.5 |
| Cold channel, 500 / 2,000 posts | 5.1 / 4.1 | 5.1 / 4.1 | 5.0 / 4.1 |
| Screen reader, 500 / 1,999 posts | 1.25 / 2.64 | 1.20 / 2.51 | 1.21 / 2.51 |
| Sidebar, 3,500 channels: own groups / server categories | 0.24 / - | 0.23 / 0.22 | 0.23 / 0.21 |
| Sidebar, 500 DMs, 300 s idle | 4 requests | 4 | 4 |
| Threads window, 200 rows, 3,500 channels | 0.71 | 0.70 | 0.73 |
| Quick switcher, 3,500 channels | 0.35 | 0.33 | 0.34 |
| Other dialogs, steady / worst opening frame | 0.21-0.26 / 1.6 | 0.23-0.25 / 1.5 | 0.24-0.25 / 1.6 |
| Saved posts, 500, typing, median / worst | 0.43 / 1.25 | 0.43 / 1.20 | 0.44 / 1.24 |
| Message box, 5 cards | 0.21 | 0.21 | 0.21 |
| Motion: worst frame opening a thread | 1.72 | 1.69 | 1.71 |
| 1,000 priority and burn-on-read posts | 0.22 | 0.22 | 0.23 |
| A key press with 500 drafts | 0.001 | 0.001 | 0.001 |
| Live events, each | 4.3 µs | 4.3 µs | 4.3 µs |
| Channel switch / 10 idle minutes | 5 / 9 requests | 5 / 9 | 5 / 9 |
| Commands after a reconnect | 11 | 11 | 14 |
| Memory, 10,000 posts, run alone (3 runs) | 44 MB | 44 | 44 |
| Kept UI state after 1 / 10 / 40 channels | 29 / 65 / 184 | 29 / 65 / 184 | 29 / 65 / 184 |
| LaTeX, typical formula, median / start of the helper | 0.130 / 6.3 | 0.128 / 6.2 | 0.130 / 6.2 |
| `App::new` / first sign-in frame / large first frame | 0.2 / 0.6 / 3.6 | 0.2 / 0.6 / 3.5 | 0.2 / 0.6 / 3.6 |
| Demo scenes, worst steady frame | 0.19 | 0.19 | 0.20 |
| Draft merge, 8 / 64 KB, worst kind | 6.1 / 4.3 | 6.0 / 4.3 | 6.3 / 4.5 |
| Message list, 10,000 posts | 0.45 | 0.44 | 0.45 |
| Scheduled / Files window, 200 / 500 rows | 0.54 / 0.39 | 0.52 / 0.38 | 0.52 / 0.41 |
| Search window, 60 / 200 results | 0.42 / 0.56 | 0.40 / 0.54 | 0.42 / 0.58 |
| Form menu open, 800 / 5,000 people | 0.11 / 0.59 | 0.11 / 0.58 | 0.11 / 0.59 |
| PDF page of 20,000 words, hovering / all selected | 0.10 / 2.24 | 0.09 / 2.17 | 0.09 / 2.18 |
| GIF of 0.6 MB / largest picture, off the UI thread | 2.0 s / 113 | 1.9 s / 111 | 1.9 s / 110 |

- Slightly slower than the base: the Files window (0.38 to 0.41), search with 200 results (0.54 to 0.58) and the draft merge (5-10%). None is near a budget.
- The first process of a series has a cold first frame of 24-25 ms with 10,000 posts, later ones 8 ms, on both versions (`perf_memory`).
- The scenes `pdf` and `pdfzoom` still open with a slow frame (9 and 12 ms, 193 the first time the helper runs): demo mode only, as audit 9 explains.

New cases:

| Case | Next |
|---|---|
| 10,000 posts with a screen reader: first frame / steady (without: 5.7 / 0.45) | 9.5 / 1.09 |
| The same, 200 times Tab with scrolling to the focus, median / worst | 1.18 / 1.25 |
| Admin console, 50 users: without / with a screen reader | 0.12 / 0.16 |
| Sidebar, 3,500 channels listed in 20 categories: steady / after a change | 0.23 / 0.84 |
| 500 DMs with custom emoji statuses (without: 0.099) | 0.106 |
| 500 tables of 4 x 6, centred: first / steady / scrolling, median | 2.2 / 0.26 / 0.35 |
| 500 tables of 20 x 15 (the cap), centred: first / steady / scrolling, median / worst | 4.8 / 2.5 / 6.0 / 7.2 |
| The same tables without alignment | 4.7 / 2.5 / 6.0 / 7.3 |
| 500 tables whose cells wrap, centred: steady / scrolling | 0.58 / 1.38 |
| Channel header of 1,020 characters (without: 0.185) | 0.255 |
| Details window, 5,000 members: without / with a screen reader | 0.27 / 0.86 |
| Security window, all 500 sessions / tokens shown | 0.89 / 1.37 |
| My preferences read again: 5,000 / 50,000 | 0.6 / 6.9 |
| The counts kept when the connection drops, 5,000 channels | 0.14 |

## Binary

| Release files (stripped, macOS arm64) | Audit 9 | Base now | Next now |
|---|---|---|---|
| matterless | 26,299,792 | 26,299,792 | **26,382,368** |
| matterless-pdf | 5,431,248 | 5,431,248 | 5,513,872 |
| matterless-latex | 2,842,896 | 2,842,896 | 2,842,912 |
| video-helper | 440,240 | 440,240 | 440,240 |
| matterless-signin | 302,688 | 302,688 | 302,688 |

- 3.6 MB under the budget; 82,576 bytes more than at the base. By `size -m`: 40,812 bytes of machine code and 36,864 of constants. Which crates they belong to was not worked out. The new Wayland crates are only in the Linux build.
- `matterless-pdf` grew by about the same, nearly all of it code (85,660 bytes).

## What holds (by reading, unless a number is given)

- **Accessibility:** names, focus and announcements go to egui's tree only while a screen reader is connected. `kit::named` still builds a short text per button in every frame. Bringing the focus into view asks for at most 3 more frames.
- **App field groups:** fields moved into structs. No new copies in the frame were found.
- **Tables:** a still table is drawn once per frame (20 passes in 20 frames), also with cells that wrap. While scrolling, new tables make egui draw a frame twice, aligned or not (the same number of passes).
- **Offline summary:** the counts are copied once per drop. A live event costs a few lookups. The threads you follow are compared with one page.
- **Account settings:** read again after each reconnect, one request at a time, at most 50,000 looked at. Themes are parsed when they are read, never in a frame; `readable()` runs only when the colours in use change.
- **Favorites:** read again only when the server's categories are switched off, one request at a time.
- **Idle time on Wayland:** one thread, started once, asleep between events. KDE's clock file (at most 64 KB) is read on a thread of its own at the start and when the window gets the focus. On macOS and Windows the clock setting is read on the UI thread at the same moments; not timed.
- **Hidden or withheld window:** `unseen_tick` runs only when something else wakes the app: it reads the events, the badge and the burn timers. It has no loop of its own.
- **Repaints:** every `request_repaint` added since the base is a one-off or has a delay. The picture of a playing YouTube video asks for the next frame only while it moves. No demo scene asks for one when unfocused, except the splash, the burn countdown and the profile card (measured).
- **Threads:** no new pool. Downloads (4) and uploads still have threads of their own.

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in the large state: 0.45 ms steady, 5.5 ms cold. With a screen reader the cold frame takes 9.5 ms: over 8, under 16. Over 16 ms: findings 1, 2 and 3, with far more data |
| Idle asks for no repaint | Met |
| Explicit bounds | Met in what was read, except findings 4 and 6 |
| Binary under 30,000,000 bytes | Met: 26,382,368 |
| Startup | `App::new` 0.2 ms, first sign-in frame 0.6 ms, large first frame 3.6 ms. A real start of the program was not timed |

## Not measured or not read
- **Reading channels on another device** (`multiple_channels_viewed` with a memory of at most 5,000 channels) is not in this version. It is on the open branch `test/server-tests-7`. Here the event is ignored for the server on screen. It needs its own look when it is merged.
- PR 158 (drafts left by older versions), which changes draft sync.
- The app in a real window: GPU, vsync, CPU while idle or hidden, thread count, real start time.
- Any server: request counts are the commands the window sends, and the requests behind them were read in the code.
- Playing video and sound, spell check, the real PDF helper, and anything on Windows or Linux (Wayland, KDE, D-Bus).
- What the time in finding 3 is spent on, and allocations per frame.
- The budgets for function and file size: left to the Ponytail audit.
- Read only in part: `src/admin/`, `scheduled.rs`, `teams.rs`, `picker.rs`, `history.rs`, `around.rs`, `channels.rs`, the rest of `draftsync.rs`. Not read: updates, `latex.rs`, the helpers' code, tests, packaging.
