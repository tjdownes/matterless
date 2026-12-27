# Performance audit 8: `next` at 28b7fc0

**Two P1s, both in playing sound. Sound files stop after about a second and freeze the window for up to 2 s; opening the sound device blocks one frame for 84-97 ms.** Audit 7's P1 is fixed: with a screen reader, 500 posts take 1.3 ms a frame instead of 7.5. Ordinary frames are unchanged since audit 7 (23a50eb). Three new P3s.

**Method:** as audit 7. Release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no Mattermost server, Apple M5 Max.
- 23a50eb and 28b7fc0 were built from `git archive` copies and run alternately. The frame table is the best median of 3 rounds. Other sessions kept the load at 8-16.
- New paths were measured with temporary tests in the scratch copies only, which also counted allocations. No product code changed.
- Other servers: up to 10 fake servers in a separate process (REST answers and a WebSocket).
- Real window: demo mode, 50 s a run, counting frames, CPU time, threads and memory.

## Findings

**1. P1: a sound file stops playing after about a second, and the window freezes** (`video.rs:383-396`; mtl-1qn7)
- `match audio::lock(ring).push(..)` holds the ring's lock during the 3 ms sleep that waits for room, then takes it again at once. The window and the sound device rarely get it.

| 180-200 s files (M4A, MP3, WAV) | As shipped | Lock released before the sleep (scratch copy) |
|---|---|---|
| Slow frames | 18-2,078 ms | worst 17 ms |
| Playback after 10 s | ended at 0.2-2.2 s | still playing, 6 of 6 runs |
| Real window, 2 to 50 s | nothing drawn, 3 of 3 runs | plays on (1 run) |

- From the code: the late sound buffers reach the app as a device error, any device error counts as a dead device (`audio.rs`, error callback), and the rest of the sound is thrown away (`player.rs:370`).
- Videos with sound played well (2 runs, 720p): their picture queue fills first. The code dates from 8bf359c; sound files (new since audit 7) are the first to reach it.
- Fix: `let took = audio::lock(ring).push(..);`, then `match took`. Also ignore cpal's `Xrun` error, which means one late buffer.

**2. P1: the sound device is opened and closed on the UI thread** (`player.rs:243`; mtl-2x8f)
- Opening: 84 and 97 ms the first time in a process, then 8-43 ms. The very first one of this audit took 1,467 ms (seen once). Closing: 38-49 ms each time.
- It is one frame per click on Play or Close, for videos too. P1 follows the README's rule.
- Fix: open and drop the device on its own thread, and start the helper when it is ready.

**3. P3: a busy other server wakes the window every 10 s, even when its unread total stays the same** (`servers_live.rs:225-241`; mtl-zrcp)
- 6, 17 and 57 wake-ups a minute with 1, 3 and 10 busy servers. In a real window, 10 busy servers cost 40-50 frames in 30 s, shown or hidden, and about 0.1 s of CPU time.
- Fix: send the total only when it changed.

**4. P3: a playing sound file draws 86 frames a second instead of 10** (`video.rs:476`; mtl-556y)
- Measured with finding 1 fixed in the scratch copy: 862 frames and 0.4 s of CPU time in 10 s. From the code, every sound packet wakes the window.
- Fix: do not wake for sound packets.

**5. P3: many deleted posts after a reconnect make one slow frame** (`drain_posts.rs:216-226`; mtl-17eb)
- Each deleted id walks all held posts. 1,000 deletes with 3,000 posts held (both are the maximum): 23.6 ms. 100 deletes: 2.8 ms. 500 posts held: 1.4 ms.
- Over 16 ms, but P3: it needs 1,000 loaded posts deleted while the connection was down.
- Fix: collect the ids in a set and filter the posts once.

**Existing bead:** the binary is 32.36 MB against 31.83 MB (+0.52 MB, target 25 MB, mtl-torq). The app's dependency tree did not change, so the growth is its own code.

**Closed since audit 7, checked here:** mtl-uzss (screen reader) and mtl-r8qt (spell check never settles). mtl-b6ku (Linux suggestions) moved to the worker pool; read in the code, not run.

## What merged since audit 7

**Screen reader list.** Frames with the accessibility tree on, 23a50eb / 28b7fc0:

| On screen | Tree off | Tree on | Allocations a frame, on |
|---|---|---|---|
| 100 posts | 0.23 / 0.21 ms | 2.12 / 0.97 ms | |
| 500 posts (the default) | 0.26 / 0.24 ms | 7.45 / 1.32 ms | 96,301 / 18,380 (29.8 / 3.7 MB) |
| 1,000 posts | 0.29 / 0.28 ms | 14.9 / 1.77 ms | |
| 1,999 posts | 0.37 / 0.36 ms | 31.3 / 2.66 ms | 353,208 / 38,203 (111 / 6.5 MB) |
| 2,001 posts (no nodes for rows out of view) | 0.37 / 0.36 ms | 1.07 / 1.04 ms | |
| 100 posts and a thread of 990 replies | 0.35 / 0.34 ms | 15.3 / 1.92 ms | |
| 100 posts and a thread of 1,990 replies | 0.38 / 0.38 ms | 30.9 / 2.97 ms | |

Typing costs the same as a steady frame. Walking up message by message (300 steps): median 1.45 ms, worst 1.88 with 500 posts; 3.02 and 3.76 with 1,999. At most 11 rows are laid out.

**Custom themes.** Dark 0.258, Denim 0.257, custom 0.262 ms a frame, with 1,942-1,944 allocations. `pal()` copies 96 bytes in 1.2 ns. A custom theme is worked out once per change, in 3.5 microseconds.

**Other servers' live connections**, 90 s each, headless process:

| Servers | CPU time, idle / busy | Memory, idle / busy | Threads | UI wake-ups a minute, idle / busy |
|---|---|---|---|---|
| 0 | 2 / 2 ms | 16.2 / 16.1 MB | 2 | 0 / 0 |
| 1 | 4 / 19 ms | 21.4 / 21.9 MB | 4 | 0 / 6 |
| 3 | 6 / 42 ms | 22.3 / 24.0 MB | 6 | 0 / 17 |
| 10 | 11 / 117 ms | 28.5 / 28.2 MB | 13 | 0 / 57 |

- Busy: 2 messages a second on each server. The first server adds about 5 MB, each further one 0.5-1 MB. One thread per server; each wakes every 2 s.
- Requests per server: 4 at the start, then none while idle. While busy, one count every 10 s and one per channel for its settings.
- Real window hidden at 20 s with 10 idle servers: 0 frames in the next 30 s.
- The session check (every 5 minutes and after a 401) was not in this commit. It has since reached `next` with PR 116 and was not measured.

**LaTeX formulas.**

| Case | Result |
|---|---|
| Setting off, or on with no formula on screen | 0.26 / 0.27 ms, the same 1,942 allocations |
| First formula, including the helper's start | 1.8-3.9 ms, off the UI thread |
| Next small formulas | median 0.10-0.14 ms, worst 0.36 |
| Largest picture tried (7 MB) | 3.0-3.9 ms |
| 50 formulas in one message | all there after 159 ms, worst frame 3.4 ms, then 0.28 ms (off: 0.21) |
| 500 posts with 10 formulas each | 0.58 ms, 7,261 allocations |
| Helper while idle | 4.9 MB, no CPU time in 10 s |
| App memory, 200 large pictures | 14 MB before, 27 MB at most and after |

**PDF preview.** Times include a new helper process for every page. Pages are drawn at up to 2,048 pixels.

| Page | Time |
|---|---|
| Text, 1 page or 300 | 14 ms (161 ms the first time) |
| 12-megapixel photo | 37-39 ms |
| 20,000 curves | 530 ms |

A kept page takes 11.3 MB and all of them at most 64 MB. While pages are drawn, viewer frames take 0.36 ms (worst 0.81, 715 frames).

**Admin console.** Nothing asks the server again while idle (100 frames each).

| Page | Steady frame |
|---|---|
| OAuth apps, 200 | 0.13 ms |
| Plugins, 1,000 rows | 0.14 ms |
| Permissions table | 0.17 ms |
| Permission editor with the longer list, worst column | 0.36 ms (audit 7: 0.18) |
| Team scheme with 200 teams, without / with its editor | 0.34 / 0.53 ms, up to 4,277 allocations |

The permission editor and the list of up to 200 teams are rebuilt every frame. At this cost that is fine.

**Spell check** with the Mac's own checker and made-up Korean words, 23a50eb / 28b7fc0 (second of 2 rounds):

| Case | Result |
|---|---|
| Key press at 500, 4,000 and 16,000 characters | 0.41 / 0.44, 1.39 / 1.43, 4.78 / 4.88 ms |
| Paste of 16,000 characters, 2,300 distinct words | first frame 11.8 / 12.1 ms, 139 / 149 ms in all |
| 4,900 distinct words | never settles, 7.1 ms a frame / settles, 0.29 ms |

One frame of the last case took 47 ms in one of two rounds; the cause was not found. The checker opens once per run: the first frame took 8-9 ms, and 193 and 27 ms in the first two runs.

**Deleted posts on reconnect.** One more request (`posts?since=`). The custom emoji list is no longer read on every reconnect, so the count stays at 8 commands the first time, then 6.

## Healthy (23a50eb / 28b7fc0)

| Case | Result |
|---|---|
| Steady frame, 500 / 10,000 posts | 0.26 / 0.24, 0.92 / 0.91 ms |
| Allocations a frame, 500 posts | 1,914 / 1,942 (1.15 / 1.16 MB) |
| Window drag, 10,000 posts, median / max | 2.08 / 3.79, 2.01 / 3.52 ms |
| Main window with a thread of 3,000 replies | 0.42 / 0.44 ms |
| Sidebar, 3,500 channels | 0.28 / 0.28 ms |
| Threads window, 200 rows, 3,500 channels | 0.77 / 0.79 ms |
| Quick switcher, 3,500 channels (mtl-m7zf) | not run / 0.78 ms |
| Applying 500 x 16,000 server drafts, once | 8.7 / 8.6 ms |
| Events | 5.0 / 5.0 microseconds each |
| `App::new`, large first frame | 0.2, 3.9 / 4.3 ms |

| Release files | 23a50eb | 28b7fc0 |
|---|---|---|
| matterless | 31,833,008 | 32,356,784 |
| matterless-pdf | none | 5,835,440 |
| matterless-latex | none | 3,227,344 |
| video-helper | 519,312 | 519,344 |
| matterless-signin | 341,904 | 341,904 |

| Real window, 28b7fc0 | Frames from 20 to 50 s | CPU time in those 30 s | Threads | Memory |
|---|---|---|---|---|
| Plain, or with formulas | 0 | 0-0.01 s | 8 | 112-114 MB |
| Hidden at 20 s | 4, all in the first second | 0.02 s | 8 | 114 MB |
| 10 idle servers, hidden | 4, all in the first second | 0.01 s | 18 | 116 MB |
| 10 busy servers, hidden | 64 | 0.12 s | 17 | 119 MB |

One of the 8 threads is the measurement's own. Audit 7 had 7 threads and 110 MB.

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in ordinary use, now with a screen reader too. **Broken by** findings 1, 2 and 5. Other one-off frames over 8 ms: large drafts (8.6), a long paste (12), the first spell check |
| Idle asks for no repaint | Met: `perf_scenes_idle` shows the same as before on all 79 scenes, and the real window stays still. Exception: finding 3 |
| Explicit bounds | New ones: 256 formula pictures and 32 MB, 64 MB of PDF pages, 8,000 checked words. The list of servers still has no cap (one thread each), but only the user adds to it |
| Binary under 25 MB | Missed: 32.4 MB (mtl-torq) |

## Not measured
- The session check for other servers, and anything else merged after 28b7fc0.
- Finding 1 with the volume up (the tests were muted), after a seek, or while paused; the device error itself was not logged.
- A real screen reader, GPU time, vsync, and a real Mattermost server or network.
- Windows and Linux: helpers, sound, tray, spell checkers.
- The old commit in a real window, a real hide through the close button, and servers that are slow or offline.
- Which modules made the binary grow (`cargo-bloat` is not installed).

## Fixed since
All five findings are fixed on `fix/performance-8`; the numbers are in the changelog. One correction to finding 1: videos were affected too, when they have fewer than about 6 pictures a second (the picture queue holds 46, the sound ring 8 s). A 5 fps file lost its sound after about a second, with frames of up to 507 ms. That is in 0.3.0 to 0.5.0; sound files were never in a release.
