# Performance audit 11: `next` at 134387f (file browser and offline copy)

**No P1. One new P2, three new P3s.** The file browser and the offline copy are cheap in frames: the Files window draws in 0.2-0.6 ms with 5,000 files (1.5 ms with a screen reader), and the copy costs the window's thread under 1 ms except in one path. Older frame costs did not move. The binary is 26.8 MB, 0.38 MB more than at audit 10.

**Method:** release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, same Mac as audit 10.
- Scope: what was merged after audit 10 (a5bfea0..134387f), mostly the file browser (spec 078) and the offline copy (spec 079).
- The README's `perf_*` set ran 3 times, the other `perf_*` tests once (the table and screen reader ones 3 times). The base was not built again: comparisons are with audit 10's numbers.
- Load (1 minute) 2.2-3.3; other audits were at work on this Mac.
- Temporary scenes for the file browser and the offline copy (5,000 files with pictures and hostile names; 50 saved channels of 200 messages of 150 to 16,000 characters) were run and then removed. Source files are unchanged.

## Findings

**1. P2: a server switch applies waiting deletions and edits on the window's thread, reading every saved channel** (`offline_ui.rs:303` `finish_copies`, called from `servers.rs:426`)

| Messages of (characters), 50 channels | On disk | `finish_copies` with one deletion waiting (median / worst of 15) |
|---|---|---|
| 150 | 2.7 MB | 5.8 / 7.0 ms |
| 2,000 | 21 MB | 10.6 / 11.1 ms |
| 5,000 (every file at its 1 MB limit) | 50 MB | 19.0 / 19.4 ms |

- Over 16 ms only with all 50 files full, so P2 and not P1. Slower disks and CPUs will reach it sooner. With nothing waiting it costs nothing.
- At quit the same work is needed and nobody sees the delay.
- Smallest fix: run `offline::run()` only at quit (`main.rs:1982`). At a switch, `push_changes` and `save_copy` already hand the jobs to the pool, which lives on.

**2. P3: the file grid keeps 16 pictures, about one screenful, each made for 1,024 px** (`pics.rs:27` `MAX_PICTURES`, `files/browser.rs:243` `thumb`, `api/media.rs:228`)
- A 1280x800 window asks for 16 pictures (grid) or 14 (list), and up to 20 more where a scroll stops. Those of the screen before are dropped, so scrolling back downloads `/preview` again. Nothing is kept on disk.
- Each is decoded to at most 1,024 px (up to 4 MB as a texture) for a tile of about 180 pt, or a 32 pt square in the list. By calculation 40-80 MB while the window is open, bounded by what is in view.
- Smallest fix: decode the browser's pictures to about 384 px under their own key; then more can be kept (64 take under 40 MB). The list could use the server's thumbnail.

**3. P3, by reading: pictures of places scrolled past are still downloaded first** (`mediathreads.rs:129` `media_loop`)
- One thread, first in first out, nothing cancelled. Each stop in the grid queues a screenful; after a few stops, or after closing the window, the pictures now in view (also those of the chat, which share the queue) wait behind them.
- Smallest fix: before a fetch, skip a key that was not drawn lately and forget its `Loading` state.

**4. P3: one deleted message reads all saved channels** (`offline.rs:412` `change`)
- The event does not name the channel, so up to 50 files (50 MB) are opened, decrypted and parsed in the background: 5.7 ms at 150 characters, 19 ms with full files, once per batch of deletions. One pool thread does it and the window does not wait (finding 1 aside). The code marks it `shortcut:`.
- Fix if noticed: keep the message ids of each file in memory.

**Audit 10's findings, measured again** (beads still open)

| Finding | Audit 10 | Now |
|---|---|---|
| Channel list read again, 3,500 / 5,000 / 10,000 (mtl-i4nh) | 8.3 / 17.0 / 66 ms | 8.3 / 16.9 / 68 ms |
| Missed summary, 3,500 / 8,500 (mtl-sgdn) | 4.9 / 34 ms | 4.7 / 32 ms |
| First read of 500 drafts of 16,000 (mtl-ttip) | 16.2 ms | 16.4-19.2 ms |
| Status emoji asked with a screen reader (mtl-2lzq) | 499 | 501 commands |

mtl-ifoo and mtl-8c3w were not looked at again in code; the table entries still grow (201 and 291).

## File browser (5,000 files, pictures ready)

Milliseconds, median / worst.

| Case | Steady | Scrolling |
|---|---|---|
| Grid, short names, 500 posts behind | 0.28 / 0.31 | 0.32 / 0.70 |
| The same, 10,000 posts behind | 0.60 / 0.83 | 0.64 / 0.97 |
| List | 0.28 / 0.45 | 0.31 / 0.65 |
| Names of 300 wide letters, grid / list | 0.32 / 0.34, 0.31 / 0.40 | 0.60 / 0.76, 0.51 / 0.70 |
| Names of 280 combining marks | 0.40 / 0.44 | 0.77 / 0.87 |
| Screen reader, short / long names | 1.36 / 1.91, 1.46 / 2.27 | 1.42 / 2.36, 1.74 / 2.13 |

- First frame with the rows: 0.7-1.8 ms.
- A sender's name arriving (the filter and order are worked out again): 0.7-0.9 ms, 1.4-1.6 ms with long names sorted by name or searched.
- All 5,000 selected: 0.36-0.52 ms.
- No picture is asked for while the list moves. Idle, the only repaint asked for is in about 220 ms, the search box's cursor.

## Offline copy

Milliseconds, median of 15; range over message lengths of 150 to 16,000 characters.

| Work | Thread | Time |
|---|---|---|
| Taking the open channel to be written (at most every 5 s, and at a channel switch) | window | 0.02-0.10 |
| Writing it: list, page, encryption, sweep | pool | 0.8-2.8 |
| `offline_tick` while a write waits | window | under 0.005 |
| Showing a copy (read, decrypt, parse) | window | 0.25-0.54 |
| Looking for a copy at a start without a connection | window | 0.06 |
| Sign-in: removing other people's copies | window | 0.05 |

- Bounds hold: 50 channels of 1 MB at most, a list of 256 KB, 5,000 waiting changes, 100 waiting lists.
- Disk writes: a busy open channel is rewritten as a whole every 5 s: about 53 KB a time with short messages (38 MB an hour), at most 1 MB (720 MB an hour).
- Key and startup (by reading): the keychain is asked on a thread, and clearing old copies runs on a thread.
- Idle (by reading): no timer of its own when nothing changed; a session started offline asks again every 30 s.

## Other benchmarks

| Case | Audit 10 | Now |
|---|---|---|
| Steady frame, 500 / 10,000 posts | 0.20 / 0.45 | 0.19-0.20 / 0.45 |
| Window drag, 10,000 posts, median / worst | 1.24 / 2.24 | 1.23 / 2.23-2.28 |
| Cold first frame, 10,000 posts | 5.5 | 5.6-5.8 |
| Sidebar, 3,500 channels | 0.23 / 0.21 | 0.23 / 0.21 |
| Screen reader, 500 / 1,999 posts | 1.21 / 2.51 | 1.21-1.27 / 2.51-2.93 |
| Files window, 500 rows / 5,000 rows | 0.41 / - | - / 0.27 |
| Tables 20 x 15, scrolling, median | 6.0 | 5.9-7.2 |
| Channel switch / 10 idle minutes | 5 / 9 requests | 5 / 9 |
| Sidebar, 500 DMs, 300 s idle | 4 requests | 4 |
| Commands after a reconnect | 14 | 14 |
| Memory, 10,000 posts, run alone (3 runs) | 44 MB | 44-45 MB |
| `App::new` / first sign-in frame / large first frame | 0.2 / 0.6 / 3.6 | 0.2 / 0.6 / 3.5 |

Demo scenes: only the splash asks for continuous repaints.

## Binary

| Release files (stripped, macOS arm64) | Audit 10 | Now |
|---|---|---|
| matterless | 26,382,368 | **26,762,928** |
| matterless-pdf | 5,513,872 | 5,513,872 |
| matterless-latex | 2,842,912 | 2,842,912 |
| video-helper | 440,240 | 440,240 |
| matterless-signin | 302,688 | 302,688 |

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in the large state. Over 16 ms only far beyond it: finding 1, and audit 10's findings 1-3 |
| Idle asks for no repaint | Met |
| Explicit bounds | Met in what is new; the picture queue is bounded only by the number of files (finding 3). Audit 10's findings 4 and 6 are open |
| Binary under 30,000,000 bytes | Met: 26,762,928, 3.2 MB spare |

## Not measured or not read

- The app in a real window: GPU, texture upload, CPU when idle or hidden, real start time.
- The real keychain (how long it takes to answer at a start), and a keychain that asks the user.
- Picture downloads and decoding in the browser against a server; findings 2 and 3 rest on command counts and code.
- A mouse wheel with notches, which may look like a list at rest between two notches.
- A slow disk, a network home folder, Windows (the lock file and folder checks) and Linux.
- Disk full or a write that fails.
- Not read: the new server tests, updater, launcher, tray and D-Bus changes. `store.rs` and `drain_*.rs` only where the two features call them.
- Which code the 380 KB of binary growth belongs to.
- The budgets for function and file size: left to the Ponytail audit.
