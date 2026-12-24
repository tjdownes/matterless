# Performance audit: `next` at 7c6ab3b

**Nothing I measured breaks a budget, and there are no P1 or P2 findings.** The sidebar and upload/paste fixes hold.

**Method:** release build, headless (`main_ui` plus tessellation), demo mode, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, on an Apple Silicon Mac. Other builds and a VM were running (load 8-45).
- The before/after and standard timings below are from three repeat runs at load about 8-20, which agreed closely.
- The X card, browse and admin timings are single runs at load about 20-25, so treat differences under 30% as noise.

## Re-measured fixes

**Sidebar (37394c3 against its parent, same sitting, 3 runs each)**

| Case | Before | After |
|---|---|---|
| Sidebar, 3500 channels | 0.72 ms | 0.31 ms (0.29-0.30 with server categories) |
| Steady frame, 500 posts | 0.38 ms | 0.26 ms |
| Quick switcher, 3500 channels | 1.20-1.25 ms | 0.79-0.80 ms |

- 100 idle frames rebuild the sorted lists 0 times.
- Each live post rebuilds them, in the open channel or another (100 rebuilds for 100 posts).

| Channels | Steady | Rebuilding every frame |
|---|---|---|
| 800 | 0.13 ms | 0.24 ms |
| 3500 | 0.30 ms | 0.68 ms |
| 10,000 | 0.68 ms | 1.74 ms |

**Upload and paste memory** (process size sampled during the operation)

| Case | Extra peak memory | Time |
|---|---|---|
| Paste 3840x2160, plain or noisy (noisy PNG 34.5 MB) | 0-1 MB beyond the image itself | 20 / 142 ms |
| Paste 5656x5656 (32 MP, the limit), plain | 0 MB beyond the 122 MB image | 57 ms |
| Thumbnail of a pasted picture | 33 MB (8 MP), 123 MB (32 MP), one at a time | 22 / 61 ms |
| 4 uploads of 50 MB at once, local sink | 3 MB | 35 ms |

I did not re-run the old code. From the diff, it held each upload file whole (about 200 MB for that last case) and a second RGBA copy plus the PNG on paste.

## New per-frame code

| Code | Result |
|---|---|
| X preview cards, 500 posts | 0.31 ms with cards on or off |
| X preview cards, 10,000 posts | 1.32 ms on against 1.07 ms off; window drag 2.5 ms both |
| 16k-character message full of status links | link search 0.012 ms per call; frame under 0.9 ms |
| Browse channels, 5000 rows | 0.41 ms against 0.26 ms base (800 joined); 0.64 against 0.45 ms (3500 joined) |
| Browse, applying one page of 200 | at most 0.62 ms; 26 member-count requests over all 25 pages |
| Admin Edition, Site and Team Statistics | 0.31-0.32 ms against 0.26 ms; no continuous repaint |
| Scheduled list | see finding 1 |

## Findings, ranked

**1. P3: the open Scheduled list draws every row every frame** (`scheduled.rs`, `scheduled_entries`)

| Items | 800 channels | 3500 channels |
|---|---|---|
| Closed | 0.25 ms | 0.43 ms |
| 20, open | 0.31 ms | 0.59 ms |
| 200, open | 0.81 ms | 2.03 ms |
| 200 of 16k characters, open | 1.00 ms | 2.24 ms |

- Rows out of view are not skipped, and each one searches the channel list from the start. The test put the target channel last in the 3500 case.
- It stays within the 8 ms budget. If it matters, skip off-screen rows as `chan_row` does.

**2. P3: the scheduled list is refetched without coalescing, on the ordered worker**
- 50 "scheduled post changed" events arriving one per frame produced 50 list requests. The same 50 arriving at once produced 1.
- The request runs on the ordered worker (`worker.rs:451`), so sends and edits wait behind it.
- From the code, your own change probably causes two fetches: one from the answer and one from the server's event.
- Several messages falling due in the same minute would give one fetch each.
- Fix: allow only one list request in flight, and keep the stale flag until it answers.

**3. P3: binary size is still over the 25 MB budget**
- It is 28.45 MB, against 28.4 MB at the last audit (bead mtl-torq).

**Known, unchanged:** the quick switcher still costs about 0.55 ms over the base frame (mtl-m7zf).

## Healthy
- **Window drag at 10,000 posts:** median 2.2 ms, max 3.9 ms. One run at load 44 showed a 47.5 ms maximum, which did not recur in three quieter runs.
- **Steady frame at 10,000 posts:** 0.97 ms.
- **Threads:** 3000 replies add 0.53 ms (run at load 44).
- **Events:** about 4.9 µs each; a busy channel peaks at 0.9 ms per frame.
- **Memory:** 54 MB process size with 10,000 posts in the headless test.
- **Startup:** `App::new` 0.3 ms; large first frame 6.5-9.7 ms.
- **Idle:** `perf_scenes_idle` now passes (finding 5 of the last audit). Idle requests are 9 commands in 10 minutes, as before.
- **Per-channel UI state:** egui temporary entries reach 802 after 200 channels with mixed posts. Code blocks and tables account for the growth in the per-shape test.

## Not measured
- A real window, GPU, vsync or whole-app memory.
- A real server or network. X card fetches were stubbed, so fetch latency and threads (capped at 4 in the code) were not measured. Admin request counts were not measured either.
- Before/after for upload and paste memory, and a noisy 32 MP paste.
- The WebSocket proxy, updater download verification and forward/reminder dialogs.
- The webhook-icon and `#` parsing fixes from the last audit.
- Windows and Linux.

I made no commits and no tracked-file changes in the main checkout. My temporary instrumentation lived in `.claude/worktrees/perf-audit`, which I removed along with its stash entry, build output and temp files. The other worktrees there, including `audit4` and `audit4-fixes`, are not mine and I left them alone. I did not write a report file into `docs/audits/` or file beads.
