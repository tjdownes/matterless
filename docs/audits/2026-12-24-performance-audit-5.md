# Performance audit 5: `next` at 548ef2d

**Ordinary frames did not regress since audit 4 (7c6ab3b) and no P1 was found.** The new cost that matters is draft sync (finding 1).

**Method:** release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, Apple Silicon.
- 7c6ab3b and 548ef2d were built from `git archive` copies and measured alternately in the same sitting, 3 runs each. Load from other sessions was 12-40, so treat differences under 30% as noise.
- The new features were measured with temporary tests added to the scratch copy only; no source file in the repository was changed. The larger draft timings repeated within 10% over 4 runs; the rows up to 50 x 2,000 are single runs.

## Findings, ranked

**1. P2: draft sync cost grows with the number and size of server drafts, on the UI thread** (`draftsync.rs` `draft_sync_tick`, `drafts.rs` `sync_drafts`)

3500 channels, typing in one box. Add the ordinary frame (0.3-2 ms) to get the real frame time.

| Server drafts | Idle frame | Per keystroke | Each frame during the 2 s send pause |
|---|---|---|---|
| 10 x 200 characters | 0.001 ms | 0.01 ms | 0.004 ms |
| 50 x 2,000 | 0.02 | 0.18 | 0.13 |
| 500 x 2,000 | - | 1.8 | 1.3 |
| 50 x 16,000 | - | 1.3 | 0.95 |
| 500 x 4,000 | - | 3.4 | 2.4 |
| 500 x 16,000 | 1.5 | **13** | **9.5** |
| 100 x 262,000 (hostile server only) | 5.4 | **31** | **30** |

- Idle frame: `sync_drafts` hashes every draft on every frame.
- While a box differs from the server, `draft_sync_tick` visits **every** key each frame, copies its text (`to_string`) and hashes it.
- The last row breaks the 16 ms limit. It needs drafts longer than a standard server accepts (`MAX_BYTES` is 256 KiB), so it is rated P2, not P1. The 500 x 16,000 row is over the 8 ms budget with ordinary data, but unusual.
- From the code: up to 500 drafts per team of up to 256 KiB each are kept in memory (128 MB per team visited). Only 50 are saved to disk.
- Applying the list once after sign-in costs 10 ms at 500 x 16,000 and 32 ms at 100 x 262,000.
- Fix: hash the borrowed `&str` without copying, and keep a set of changed keys so that a tick looks only at those (and `waiting`). Cap the total bytes taken from the server.

**2. P3: unsent drafts are all written in one frame** (`draftsync.rs`, the key loop)
- With 50, 200 and 500 drafts the server does not have, one tick queued 50, 200 and 500 `DraftSave` commands.
- Each is a pool job: 6 threads, 256 waiting. Other background work (rights, lists, names) waits behind them (see mtl-kom4).
- From the code, not run: beyond about 262 the pool refuses the job, and a refused text is not tried again until it is edited or the connection is re-established.
- It takes many boxes typed while sync was off or unavailable, so it is rare.
- Fix: allow a few writes in flight and take the next one when an answer arrives.

**3. P3: the Threads window draws every row every frame** (`threads.rs` `threads_ui`)

| Case | Frame |
|---|---|
| 0 rows, 800 channels | 0.29 ms |
| 25 rows | 0.45 ms |
| 200 rows (the cap), 800 channels | 0.85 ms |
| 200 rows, 3500 channels | 1.96 ms |

Within budget. Same shape as the Scheduled list (mtl-h4ma): each row searches the channel list, and rows out of view are not skipped.

**4. P3: the binary grew by 2.1 MB**
- 30.56 MB against 28.45 MB at 7c6ab3b (+7%), over the 25 MB target (mtl-torq). No dependency was added; so the growth is compiled code. I did not break it down (`cargo bloat` is not installed).

**Still open from audit 4:** Scheduled list rows (mtl-h4ma), its uncoalesced refetch (mtl-2yq4), quick switcher about 0.55 ms over the base frame (mtl-m7zf).

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met, except finding 1 |
| Idle asks for no repaint | Met: `perf_scenes_idle` passes on all 74 scenes. A visible animated custom emoji wakes at its own frame delay (20 ms for a 50 ms test animation), as allowed |
| Explicit bounds | Caps found for thread rows (200), bookmarks (50 per channel), emoji list (2,000), emoji textures (128 plus what is on screen; 96 animations). Server draft memory is bounded only in count and per-draft size (finding 1) |

## Request volume (commands counted from the app's own queue)

| When | Commands | Change |
|---|---|---|
| Sign-in, 3 teams, before any answer | 11 | includes `CustomEmoji` (up to 10 pages of HTTP) and `ThreadsList` |
| Then, after preferences and channel list | 10 | includes `DraftsFetch` and `Bookmarks` |
| Reconnect, channel and thread open, 20 channels visited | 8 measured | `ThreadsList` and `DraftsFetch` are new. Only the open channel is re-read |
| Channel switch, first visit | 5 (4 at 7c6ab3b) | +1 `Bookmarks`, cached afterwards |
| 10 idle minutes | 9 | unchanged |

- From the code, a real reconnect can add `Bookmarks`, the scheduled list, team unread counts (2+ teams) and server categories (option on); the test's state did not send them.
- The threads list is re-read at most every 3 s after thread events.
- Custom emoji pictures are asked for only when drawn: 330 distinct on screen gave 330 requests and none repeated over 150 more frames.

## Healthy

| Case (quiet runs) | 7c6ab3b | 548ef2d |
|---|---|---|
| Steady frame, 10,000 posts | 1.0 ms | 0.9-1.1 ms |
| Window drag, 10,000 posts, median / max | 2.4 / 4.3 ms | 2.1-2.3 / 4.2 ms |
| Thread of 3,000 replies adds | 0.19 ms | 0.18-0.24 ms |
| Sidebar, 3,500 channels, server categories | 0.29 ms | 0.28-0.31 ms |
| Memory, 10,000 posts (test run alone) | 44 MB | 45 MB |
| egui entries after 200 channels | 802 | 802 |

- **Custom emoji in text:** 500 posts with 3 or 30 each: 0.32 and 0.62 ms; 10,000 posts with 3 each: 2.0 ms. Name search over 2,000: 0.05 ms per call.
- **Bookmarks bar:** 50 bookmarks add about 0.07 ms.
- **Admin pages:** 0.2-0.35 ms with demo data.
- **Events:** about 5-6 microseconds each; unchanged.
- **Startup:** `App::new` 0.3 ms.
- **Threads:** from the diff, the new spawns are the bookmark file upload (one at a time per channel) and one-off updater helpers.

## Not measured
- A real window, GPU, vsync, whole-app memory or CPU.
- A real server or network: HTTP requests per command and reconnect storms.
- Thread count at run time.
- Admin pages with large real data (config, logs, permissions).
- Updater download and install, bookmark and emoji uploads, Save as.
- Bot card buttons and integration forms at scale.
- A minimised window with animated emoji on screen.
- Windows and Linux.
