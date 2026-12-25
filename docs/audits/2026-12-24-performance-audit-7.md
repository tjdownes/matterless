# Performance audit 7: `next` at 23a50eb

**No measured regression in ordinary frames since audit 6 (4030ed7). One P1, older than audit 6 and measured here for the first time: with a screen reader connected, frames take 8-34 ms.** Two new P3s, both in spell check.

**Method:** as audit 6. Release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no Mattermost server, Apple M5 Max.
- 4030ed7 and 23a50eb were built from `git archive` copies and run alternately, 6 rounds each. Other sessions kept the load at 12-50. Frame times are the lowest of the last 3 rounds' medians (load 12-17) unless said otherwise.
- New paths were measured with temporary tests in the scratch copies only. They also counted allocations per frame. No product code changed.
- New in this audit: a real window in demo mode (3 runs of 50 s) for idle frames, CPU time, threads and memory.

## Findings

**1. P1: with a screen reader connected, every loaded post is laid out in every frame** (`ui_center.rs:320`, `ui_thread.rs:168`, limit `a11y::KEEP_ALL_ROWS` = 2000; mtl-uzss)

| On screen | Screen reader off | On | Allocations a frame, on |
|---|---|---|---|
| 100 posts | not run | 2.3 ms | 27,800, 8 MB |
| 500 posts (the default) | 0.26 ms | 7.6-8.9 ms | 96,000, 30 MB |
| 1,000 posts | not run | 16.6 ms | 182,000, 57 MB |
| 1,999 posts | not run | 34 ms | 353,000, 111 MB |
| 2,001 posts (rows out of view skipped) | not run | 1.2 ms | 11,900, 3 MB |
| 100 posts and a thread of 990 replies | not run | 17 ms | 198,000, 63 MB |

- Each key press costs the same as a steady frame, so typing is affected.
- 4030ed7 gives the same numbers. The rule dates from 392f79f (2026-12-20).
- Rated P1 by the README's rule (measured jank over 16 ms). It needs an accessibility client, and either a long thread or history loaded with "Load earlier".
- Fix: lower the limit to about 200 rows, or give rows out of view only a labelled node. Check in VoiceOver that earlier rows can still be reached.

**2. P3: spell check never settles on a draft with more than 4,000 distinct words** (`spell.rs:25` and `:88`; mtl-r8qt)
- The word cache holds 4,000, but a checked draft (20,000 characters) can hold about 6,600 words. The cache is emptied part way, the check starts again, and the app redraws without pause.
- 4,900 distinct words: 199 of 199 frames asked for another at once. With the Mac's own checker and made-up Korean words: 100 of 100 frames, 7.5 ms each.
- This breaks the idle rule, but needs an extreme draft. Fix: a cache of 8,000, with a test.

**3. P3: Linux spelling suggestions are computed on the UI thread** (`spell.rs:214`; mtl-b6ku)
- 20 typos with the real en_US dictionary: median 9.3 ms, worst 31-33 ms, one frame per right click. This ran on the Mac; a slower Linux machine will take longer.
- macOS: median about 4.7 ms, worst 11.6 ms.
- Fix: ask on a thread, or accept it with a `shortcut:` comment.

**Existing beads:** the binary is 31.97 MB against 30.92 MB for 4030ed7 built the same way (+1.04 MB, target 25 MB, mtl-torq).

## What merged since audit 6

**Accessibility names.** Off, they cost nothing measurable: the closures that build them do not run without a screen reader. A main frame makes 1,914 allocations against 1,904, for all changes together. On, they add about 0.1% to finding 1.

**Spell check.** It runs on the UI thread, when a box's layout changes (a key press or a new width), and asks about each word once.

| Case | Off | On |
|---|---|---|
| Idle, 500 to 16,000 characters | 0.22-0.32 ms | 0.31-0.33 ms (within noise) |
| Key press, 500 characters | 0.3 ms | 0.3-0.5 ms |
| Key press, 4,000 characters | 0.6 ms | 1.0 ms |
| Key press, 16,000 characters | 2.1-2.6 ms | 2.3-3.0 ms |
| Paste 16,000 characters, 2,300 distinct words | first frame 2.4 ms, 15 ms in all | first 8.0-8.4 ms, then 20 frames of 5-8 ms, 146 ms in all |

- The first four rows use a stub checker (one run); the paste uses the Mac's own (3 runs, one with a single 17.6 ms outlier).
- The Mac's checker takes about 0.05 ms a word and 13-15 ms to open, once. The limit of 100 new words a frame leaves little room on slower machines.
- The Linux dictionary opens in 4 ms.

**Multiple servers.** Three stub servers on this computer, 125 s:
- 9 requests: one per server at the start and then every 60 s. All servers share one thread, and there is no extra WebSocket.
- Each request opened a new connection, because the client drops idle ones before the minute is over.
- From the code: an answer that changes nothing still wakes the window, about once a minute per server.
- 3 or 20 servers in the list: no measurable frame cost, menu open or closed.

**Tray icon.** `tray_tick` plus the quit check cost 3.5 ns a frame with the tray off. A changed badge redraws the icon in 0.27 ms.

| Real window, demo mode | Frames from 20 to 50 s | CPU time used from 18 to 45 s | Threads | Memory |
|---|---|---|---|---|
| Tray off | 2 | under 0.01 s | 7 | 110 MB |
| Tray on | 2 | under 0.01 s | 7 | 114-118 MB |
| Hidden to the tray at 20 s | 3 | about 0.01 s | 6 | 117 MB |

The measurement itself asked for one repaint at 20 s. After 30 s all three runs drew nothing.

**Sync fixes.** Commands queued by a reconnect: 8 the first time, then 6 (4030ed7: 6, then 5). The extra repeated one re-reads the custom emoji list, which is up to 10 requests on a server with 2,000 emoji. The first reconnect also asks again for a missing command list. The retry check for 500 failed pictures takes 0.5 microseconds a frame.

**Admin console.** Nothing is sorted per frame. Table rows out of view are not built. The permission filter and the settings values are worked out again every frame, at little cost:

| Page | Steady frame |
|---|---|
| Users, 50 rows | 0.13 ms |
| Permissions table, 995 permissions | 0.14 ms |
| Permission editor, 995 permissions per role, worst column | 0.18 ms (small data 0.12) |
| Environment pages with the new actions | 0.08-0.10 ms |
| Feature Flags, 500 rows | 0.33 ms |
| All Settings, about 3,000 rows, every section open | 0.91 ms (4030ed7: 0.95) |
| Settings pages, texts of 4,000 characters, lists of 200 x 100 | at most 0.45 ms, 0.8 with every field edited |
| The same, lists of 200 x 4,000 (not realistic) | at most 3.1 ms, 5.9 with every field edited |

## Healthy (4030ed7 / 23a50eb)

| Case | Result |
|---|---|
| Steady frame, 500 / 10,000 posts | 0.26 / 0.26, 0.97 / 0.96 ms |
| Window drag, 10,000 posts, median / max | 2.24 / 4.11, 2.24 / 4.09 ms |
| Main window with a thread of 3,000 replies | 0.46 / 0.48 ms |
| Sidebar, 3,500 channels | 0.30 / 0.30 ms |
| Threads window, 200 rows, 3,500 channels | 0.86 / 0.88 ms |
| Quick switcher, 3,500 channels | 0.79 / 0.79 ms |
| Applying 500 x 16,000 server drafts, once | 8.9 / 9.3 ms |
| Events | 4.8 / 4.9 microseconds each |
| `App::new`, large first frame | 0.2, 3.9 / 4.0 ms |
| Memory added by 10,000 posts | about 5 MB, both |

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met without a screen reader, apart from one-off frames: applying very large drafts (9 ms), the first frame of a long paste (8.4 ms), a Linux suggestion (up to 33 ms). **Broken with one** (finding 1) |
| Idle asks for no repaint | Met: `perf_scenes_idle` passes on all 74 scenes, and the real window stays still. Exception: finding 2 |
| Explicit bounds | New ones: 4,000 words, 8 boxes, 500 picture retries. The list of servers has no cap, but only the user adds to it |

**Request volume** (from the app's queue): 5 commands on a first channel switch and 9 in 10 idle minutes, both unchanged. New: one request a minute per other server, and the emoji list on each reconnect.

## Not measured
- Finding 1 with a real screen reader. The operating system's share comes on top of these numbers.
- GPU time, vsync, and a real Mattermost server or network.
- Windows and Linux: their tray, the Windows spell checker, and Linux suggestions on a Linux machine.
- A real hide through the window's close button (the test set the hidden state itself), and a hidden window while messages arrive.
- Switching servers, and the time a slow or offline server holds up the others in the shared thread.
- The Scheduled list (mtl-h4ma), custom emoji and bookmarks.
