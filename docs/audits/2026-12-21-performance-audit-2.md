# Performance audit 2, 2026-12-21

Branch `chore/audit-perf-2`, cut from `next` at e99011c (version 0.3.0). Report and benchmarks only: nothing outside `src/perfbench.rs` was changed.
Extends `2026-12-20-performance-audit.md` (the "first audit", and its "Fixes" section); items it found and that are still open are
referenced, not repeated.

**What this repo does:** matterless is a native Mattermost desktop client (Rust, egui). The UI runs on the main thread and redraws the
window each frame it is asked for; one ordered worker thread plus a pool of 6 make the REST calls; one thread holds the WebSocket.
**Load assumed:** one person, a large server: 300 channels + 500 DMs (+ up to 3 500 channels for the stress rows), busy channels (500 posts
held by default, thousands after "Load earlier"), threads of hundreds of replies, attachments, dialogs.

## Method, and how far to trust the numbers

- **Machine:** Apple M5 Max, macOS (Darwin 27.2.0), rustc 1.98.0, `--release`, default profile. **The machine was loaded the whole time**
  (load average 12-15 from other sessions): single numbers swing by up to 2x. Frame numbers are medians of the frames of one run; the
  baseline rows were run 2-3 times and show the range. Treat differences under 30 percent as noise.
- **Harness (headless, no window, no GPU):** `src/perfbench.rs`, the real `App` through an `egui::Context` at 1280x800, `main_ui` plus
  tessellation timed with `Instant`. It never contacts a server (empty server address, `HOME` moved to an empty folder,
  `MATTERLESS_NO_KEYCHAIN=1`); to count requests the app's command queue (`app.tx`) is swapped for a channel the test reads. It does not
  include GPU upload or drawing, and it runs egui's passes exactly as the app does (an egui frame may run two passes; see finding 1).
- **New ignored benchmarks (committed, `src/perfbench.rs`):** `perf_scenes_idle`, `perf_dialogs`, `perf_composer`, `perf_motion`,
  `perf_sidebar_dms`, `perf_priority_burn`, `perf_saved_filter`, `perf_events`, `perf_memory`, `perf_startup`, `perf_switch_requests`,
  `perf_cold_rows`, `perf_state_growth`, `perf_state_by_shape`. The first audit's `perf_resize`, `perf_thread`, `perf_sidebar` were re-run unchanged.
  Run: `cargo test --release --no-run`, then `HOME=$(mktemp -d) MATTERLESS_NO_KEYCHAIN=1 target/release/deps/matterless-<hash> --ignored --nocapture --test-threads=1 perf_<name>`.
  `perf_scenes_idle` is an assertion test (it fails on a scene that repaints continuously).
- **Worker pool latency** used a throwaway test inside `src/worker.rs` (the pool type is private); it was reverted and is not committed.
- **Memory:** process resident size (`ps -o rss=` inside the test, and `/usr/bin/time -l` for the peak). The app crate forbids `unsafe`, so
  no counting allocator: heap numbers are not comparable with the first audit's live-bytes counts; compare RSS with RSS only.

## Metrics, before (first audit) and now

Frame = layout + tessellation, ms, steady state unless noted. "First audit" is its after-fix column where one exists.

| Scenario | First audit | Now |
|---|---|---|
| 500 posts + 800 sidebar rows, steady | 0.87 (before the sidebar cull) | 0.37-0.45 |
| 10 000 posts, steady | 1.45 | 1.08-1.45 |
| Window drag, 500 / 2 000 / 10 000 posts (median, max) | 0.88 (1.2) / 0.99 (2.2) / 1.79 (11.9) | 0.41-0.46 (0.65-0.98) / 0.57-0.60 (1.9-2.4) / 1.16-1.52 (9.6-12.6) |
| **First (cold) frame**, 500 / 2 000 / 10 000 posts | 15.9 (13.5-21.5, a channel switch) / not given / 260-285 | **17.7-25.5 / 56-65 / 257-317** (unchanged: finding 1) |
| Thread of 200 / 1 000 / 3 000 replies, thread adds | 0.14 / 0.17 / 0.24 | 0.12-0.24 / 0.14-0.28 / 0.23-0.37 |
| Thread first frame, 200 / 1 000 / 3 000 replies | not given / 27 / 79 | 6-10 / 27-43 / 76-113 (real threads are capped at 1 000) |
| Sidebar only, 3 500 channels | 0.91 | 0.77-0.84 |
| Sidebar, 500 DMs, avatars not loaded, 30 frames | not measured | 0.24 median, 1.34 max; 2 commands in frame 1, 0 after |
| Sidebar scrolled through 40 steps | not measured | 55 commands (avatars only for rows in view), 56 avatar entries |
| Presence polling (idle, 5 simulated minutes / 10 minutes) | 5 POSTs a minute, from code | 4 poll commands in 300 s; 9 commands of any kind in 600 s idle |
| Channel switch: commands | `Read` + `Posts` (from code) | 2 commands in the first frame, none after (measured) |
| `App::new` / first login frame | 2.4-7.2 / 1.2-4.4 | 0.2-0.3 / 0.7-0.9 (cause of the drop not investigated: the harness starts with an empty `HOME`) |
| First frame of the demo signed-in window (12 people, 35 posts) | not measured | 4.8-5.2, then 0.2 |
| First frame of the large signed-in window (800 rows, 500 posts) | 26-41 (first frame ever, with fonts) | 16.2-16.9 |
| Boot splash frames | not measured | 0.00-0.04 (median 0.00): negligible, but it repaints at the display rate |
| Release binary | 30.45 MB | 31.70 MB (30.2 MiB; same within the unit used then); stripped copy 25.97 MB (-18 percent) |
| Threads spawned in the app (non-test `spawn` sites) | about 22 | 22 (+2 in the separate `video-helper` process) |
| `request_repaint*` call sites | 37 | 50 lines mention it, comments and tests included (new: transitions, dialogs, priority/burn, threads list); each one read: event- or condition-driven |
| Cmd producers (`cmd(Cmd::..)` sites) / `Cmd` variants | not counted | 120 sites / 86 variants |

### New: composer, uploads, transitions

| Scenario (500 posts open) | Result |
|---|---|
| Composer with 5 attachment cards (3 done, 2 uploading, 3 with thumbnails), steady | 0.39 ms (0.37 with no cards) |
| Same, format bar toggled on (collapse animation, 30 frames at 60 Hz) | median 0.39, max 0.55 ms; no jump (the existing `the_real_format_bar_toggle_moves_the_list_smoothly` test passes) |
| Cards idle, repaint request | **none with no card uploading; 0 ns (every frame) while 2 cards upload** (finding 3, mtl-8ztp) |
| Motion on vs "Reduce motion", steady | 0.36 vs 0.37 ms: no difference |
| Hover sweep over sidebar and messages, 120 frames | 0.38 median, 0.50 max (reduced: 0.38, 0.47) |
| Channel switch fade, 20 frames | median 0.40, first frame 12.6-13.1 ms (the cold layout of finding 1), same with reduced motion |
| Thread panel opens, 20 frames | median 0.49-0.51, first frame 6.3 ms |
| One new message per frame for 600 frames (busy channel, fresh-row fade) | 0.48 median, 1.16 max ms |
| `Fresh` (fade) state | at most 3 posts (code) |
| Hover fade state | the row under the pointer and the last three (code); 719 -> 725 egui temp entries after a 120-frame sweep |
| Collapse state | one `f32` per fold id (6 entries after 3 channels), bounded by the fixed ids |
| **egui temp entries per channel visited** | **+700 per 500-post channel, never freed: 141k entries and +58 MB RSS after 200 channels** (finding 2) |

### New: demo scenes, idle repaint (`perf_scenes_idle`, all 41 scenes, 3 simulated seconds at 60 Hz, window focused and not)

| Result | Scenes |
|---|---|
| No repaint request after 2.2 s, focused or not | 29 of 41 (all menus, settings, admin, thread, about, confirms, details, card, profile, status, notif, files, threads, jointeam, leaveteam, link, confirmread, archived, priority, login, main, rich*) |
| Wake-ups only while **focused** (a focused text box blinks its cursor, a wake-up about twice a second); none unfocused | saved, switcher, picker, dm, dm2, create, browse, search, pinned, catnew |
| Wake-ups every second, focused or not | priority2 (burn-on-read countdown: expected) |
| Continuous (display rate) | splash (the "restoring sign-in" screen: expected while it waits; how long it can last was not measured) |

The ignored test asserts the rule and passes with those two documented exceptions. Opening a dialog costs 0.2-1.3 ms in these small scenes.

### New: the dialog kit at scale (`perf_dialogs`, over 500 posts + 800 sidebar rows; plain frame 0.4-0.6 ms)

| Dialog | Opening frame | First frame with data | Steady frame |
|---|---|---|---|
| Settings | 1.2-1.7 | 0.5-0.8 | 0.41-0.61 |
| Admin console | 1.1-1.3 | 0.5-0.6 | 0.43-0.65 |
| Saved, 500 posts | 1.6-2.1 | 0.4-0.6 | 0.43-0.54 |
| Browse channels, 1 000 | 0.7-0.8 | 0.6-1.0 | 0.58-0.86 |
| Direct messages, 50 results | 0.9-1.2 | 0.4-0.7 | 0.42-0.65 |
| **Switcher, 3 500 channels** | 2.0-2.7 | 1.2-1.8 | **1.28-1.83** (also with a query) |
| Emoji picker | 1.4 | 0.5-0.6 | 0.47-0.70 |
| Details, 500 members offered (the roster keeps 200: `MEMBERS_MAX`) | 1.3 | 0.5-0.7 | 0.42-0.52 |

Request volume of the dialogs: Admin 1 command, Saved 3 (one per 100-post page asked), Browse 1, DM 1, Details 1 per opening.

### New: priority, burn-on-read, saved filter, events

| Scenario | Result |
|---|---|
| 1 000 posts, all with a priority label + acknowledgements, 250 burn-on-read, 125 live timers, steady | 0.42 ms (1 000 plain posts: 0.43) |
| `sweep_burns` with 125 timers | 0.008 ms per call; asks for a repaint every 1 s while timers run |
| Saved window, 500 posts, typing a 14-letter filter, one letter per frame | median 0.64, max 1.75 ms (steady 0.40) |
| 10 000 `PostedLive` events (half to the open channel, half to 799 others), queue drained in batches of 1 000 | drain **4.3-4.9 microseconds per event** (43-49 ms for 10 000); posts held stay at the 500 cap; RSS 39 -> 56 MB |
| Frame right after a batch of 1 000 events to the open channel | 16.2-16.7 ms (the whole list is new: finding 1) |
| Worker pool, 300 jobs submitted at once (throwaway test) | 256 taken, 43 refused with the "too many requests" error, submit cost 0.01-0.07 ms in all; 0 ms jobs: wait 0.1 ms; 5 ms jobs: median 143 ms, last 294 ms; 50 ms jobs: median 1.1 s, last 2.3 s |

### Memory, 10 000 posts + 800 + 2 700 channels + 500 DMs + 300 avatars (`perf_memory`)

RSS: 10 MB at start, 28 MB with the data built, **240 MB after the cold frame** (261 ms), 206 MB after 60 frames, 207 MB after trimming to 500 posts
(the allocator keeps freed blocks). `/usr/bin/time -l`: peak RSS 251.8 MB, peak footprint 237.5 MB. First audit: heap 202 MB right after the cold frame,
111 MB after 30 frames (a different measure). Reaching 10 000 posts takes about 160 clicks on "Load earlier": the cap is still missing (mtl-0v55).

## Findings, ranked

Beads in brackets. Gains are estimates from the numbers above.

### P1: over 16 ms, or unbounded growth

1. **The first frame of every channel lays out every loaded row** (`src/rowcache.rs:38-41` `gap` needs a measured height; the row loop is at
   `src/main.rs:4170-4180`) [mtl-5pye]
   - Measured: 17.7-25.5 ms at 500 posts, 56-65 ms at 2 000, 257-317 ms at 10 000; a thread of 1 000 replies 27-43 ms; a burst of 1 000
     events into the open channel 16.2-16.7 ms; the channel switch frame 12.6-16 ms. The cost is linear in posts (about 30-40 microseconds each).
     `perf_cold_rows` shows why: egui's second pass lays out 8 rows, so the work is the first pass, where no row has a height yet.
   - Budget: "nothing over 16 ms" fails at the default 500 posts; on a laptop 2-3x slower the channel switch stutters by 40-60 ms.
   - Fix: give unmeasured rows an estimated height (the average of the measured ones, or the last row's) so only rows near the view are laid out
     in the first pass; the `Anchor` already hides later corrections. Gain: about 15-23 ms to about 2-3 ms at 500 posts, 260-317 ms to about 3 ms at 10 000.
     The same fix covers the thread panel's first frame.

2. **A bool is stored in egui's temp memory for every post ever drawn and never removed** (`src/post_view.rs:575`, `insert_temp(focus_id, inside)` under
   `("bar-focus", post id)` every frame) [mtl-fgry]
   - Measured (`perf_state_growth`): 719 entries at start, 28.8k after 40 channels of 500 posts, 141k after 200; RSS 44 -> 102 MB (about
     0.3 MB per channel visited). Code blocks and tables add about 2 more entries per post (`perf_state_by_shape`: 1.5k per 500 plain posts' channel pair
     against 4.5k for code blocks; the source of those was not traced). egui never trims temp data, so this is unbounded for as long as the app runs.
   - Fix: write only when the value changes and `remove::<bool>` when it turns false, so only the one focused post holds an entry; trace the code-block and
     table entries the same way. Gain: removes the growth (tens of MB over a long session).

### P2

3. **A running upload repaints at the display rate** (`src/composer.rs:96` `egui::Spinner::paint_at` next to the 33 ms request at `:103`) [mtl-8ztp, comment added]
   - Measured: repaint delay 0 ns every frame while 2 of 5 cards upload; each frame 0.39 ms. Lasts up to `STUCK` = 660 s for a stuck upload. Fix: drop the
     Spinner (the moving bar alone, 33 ms).

4. **Unbounded history** (`post_cap = usize::MAX` after "Load earlier") [mtl-0v55, comment added]: 10 000 posts = 240 MB RSS peak and 260-317 ms cold frame.
   Finding 1 removes the frame cost; the cap (for example 3 000, dropping the far side) is still needed.

5. **Release profile is still missing** (`Cargo.toml` has no `[profile.release]`) [mtl-a6b, comment added]: `strip = true` takes 31.70 MB to 25.97 MB, no frame cost.

### P3

6. **The quick switcher costs 1.3-1.8 ms a frame at 3 500 channels** (+1 ms over the plain frame, all hits rebuilt each frame) [mtl-m7zf]. Cache by query and `chan_rev`.
7. **One FIFO queue for every background job** (`src/worker.rs:60`, `Pool`) [mtl-kom4]: 256 jobs of 50 ms ahead of a user action means a 2.3 s wait; a full queue refuses with an error, no growth. Add a short lane for user-triggered jobs.
8. **Sidebar re-sorts every frame** (`sidebar_lists`) [mtl-n1ts, comment added]: 0.77-0.84 ms at 3 500 channels, below noise at 800. Suggest P3.
9. **Open earlier items, unchanged by this audit:** `channel_posts` set per frame (mtl-l6kg, 10 000 posts 1.1-1.5 ms steady), uploads hold whole copies (mtl-dmdy), no 429 handling and a flat 3 s reconnect (mtl-7m9). Not re-measured (no server).
10. **Splash repaints at the display rate while it waits** (`src/boot.rs`, the "restoring sign-in" screen): 0.00-0.04 ms a frame, so the cost is wake-ups, not CPU; its maximum duration was not measured (the REST timeout is 30 s). Add a 33 ms cap if it is longer than a second or two in practice. Not filed.

## Healthy

- **Ordinary frames are cheap:** 0.4 ms at 500 posts with 800 sidebar rows, 1.1-1.5 ms at 10 000; window drag stays 0.4-1.5 ms (first audit: 10-300 ms before its fix).
- **Every large dialog is under 2.1 ms to open and under 1.9 ms to draw**, including Settings, Admin, Saved with 500 posts, Browse with 1 000 channels
  and the switcher at 3 500 channels; filtering 500 saved posts while typing is 0.6 ms (max 1.75).
- **Transitions are free:** motion on and off differ by noise; fresh, hover and collapse state is bounded by design (3 posts; the hovered row + 3; fixed ids).
- **Idle is idle:** 39 of 41 demo scenes ask for no repaint when unfocused; the two exceptions are intended (splash, burn countdown). A focused text box wakes the app twice a second for its cursor.
- **Priority, acknowledgements and burn-on-read cost nothing measurable:** 1 000 posts with labels and 125 timers draw as fast as plain posts; the sweep is 8 microseconds.
- **Event handling is cheap and bounded:** 4.3-4.9 microseconds per live post, 0.5 ms a frame at one post per frame, posts held stay at 500.
- **Request volume is modest and bounded:** a channel switch sends 2 commands; 10 idle minutes send 9; avatars are requested only for rows in view (55 for a 40-step scroll),
  at most 20 a frame; presence is one command a minute (the worker sends it as 5 POSTs of 100 ids). Pool: 6 threads, queue 256, a full queue answers with an error. Thread spawn sites unchanged (22).
- **Start-up is fast:** `App::new` 0.2-0.3 ms; first frame of the demo window 5 ms.

## Budget pass/fail

| Budget | Result |
|---|---|
| Frame under 8 ms in the large state (10 000 posts, 500 DMs, 300 channels) | pass: 1.1-1.5 ms steady |
| Nothing over 16 ms | **fail**: first frame of a channel 17.7-25.5 ms (500 posts), 56-65 ms (2 000), 260-317 ms (10 000); event burst 16.2-16.7 ms; thread first frame 27-43 ms |
| Window drag at 2 000 posts under 8 ms; at 500 under 4 ms | pass: 0.6 / 0.45 ms |
| Sidebar at 3 500 channels under 1 ms | pass: 0.77-0.84 ms |
| Idle app requests no repaint (except visible animations and timers) | pass, with the upload spinner exception: **fail while an upload runs** (continuous), cursor blink 2 Hz and burn countdown 1 Hz accepted |
| Every cache, queue and pool has an explicit bound | **fail**: egui temp state grows 700 entries per channel visited (finding 2); history after "Load earlier" is uncapped (finding 4); other caches and the pool are bounded (avatars 300, pictures 16, queue 256, events 4096, burns 500) |
| Release binary under 25 MB | **fail**: 31.70 MB (25.97 MB with `strip`) |
| No file over about 1 500 lines (budget in `docs/audits/README.md`, not a performance item) | **fail**: `main.rs` 5 034, `api.rs` 1 937, `categories.rs` 1 494 (just under), `worker.rs` 1 069; the epic mtl-zmt covers `main.rs` |

## Not measured

- The real window: winit, wgpu/Metal, GPU time, texture upload, real vsync wake-ups. The harness is headless and reads egui's repaint request, not process CPU.
- The real WebSocket thread and the network: the events were put through the same channel the thread uses, but not parsed from frames; no server time, 429 or reconnect behaviour.
- Sign-in request volume was counted from the code (86 `Cmd` variants, 120 producers), not by running a sign-in; channel-switch and idle volumes were measured.
- Which egui state the code-block and table rows leave behind (finding 2), and the true bytes per entry (the 0.3 MB per channel is RSS divided by channels).
- Real avatar and picture decodes on the media threads; the texture caps are from the code (about 235-277 MB if every cap fills, as in the first audit).
- Settings tabs other than the first, Admin pages other than the first; dialogs with their data from a real server.
- The pool latency test is not committed (the pool is private to `worker.rs`); the splash's maximum duration; Linux and Windows; slower machines (scale the numbers by an unknown factor).
- Builds with other release profile options (the first audit measured them: strip -18 percent, thin LTO -26, fat LTO -34, no frame gain).

## Fixes round 2 (2026-12-20, branch `fix/perf-p1-round2`)

Measured in `--release` on the same machine in the same sitting (load average 10-12, so about 30 percent noise), before = `next` at 9cbe11b, after = this branch.
Commands: `perf_cold_rows perf_resize perf_thread perf_state_growth perf_composer` (see `docs/audits/README.md`).

| Finding | Before | After |
|---|---|---|
| 1. Cold first frame, 500 posts (`perf_cold_rows`, `perf_resize`) | 30 / 17.9 ms | 7.5 / 4.2 ms |
| Cold first frame, 2 000 posts | 64 / 61 ms | 4.7 / 4.6 ms |
| Cold first frame, 10 000 posts | 299 ms | 6.8 ms |
| Thread first frame, 200 / 1 000 / 3 000 replies | 6.6 / 27.0 / 78.3 ms | 2.4 / 2.3 / 2.8 ms |
| Rows laid out in the first frame (all passes) | all loaded (500 to 10 000) | 14 |
| Window drag, 10 000 posts, max frame | 13.3 ms | 1.4 ms |
| 2. egui temp entries after 200 channels of 500 posts (`perf_state_growth`) | 140 900 (RSS +47 MB over the run) | 801 (RSS +1 MB) |
| 3. Repaint delay while an upload runs (`perf_composer`) | 0 ns (display rate) | 66 ms |
| 4. Posts held after "Load earlier" | unbounded | button replaced by a note at 3 000 or more (soft: the page that crosses it is kept, live posts and jumps can add more) |
| Scroll up 14 000 points through never-measured rows: largest move of a visible row off its steady pace | not applicable (all rows measured at once) | 1 pt (250 pt without the same-frame correction); 22-24 two-pass frames of 387 left out (egui doubles that frame's wheel step when it re-lays-out a new table) |
| Window drag, 10 000 posts, median / max frame (estimates are cached per width) | 1.38 / 13.3 ms | 2.4 / 4.4 ms |

How: unmeasured rows get an estimated height (`rowcache::estimate`, leaning low) so they are culled like measured ones; a list whose rows were never measured and that sticks to the bottom
lays out a window at the bottom of the estimated content (`rowcache::bottom_window`), so the newest posts come first; a pending jump to the unread line forces that row to be laid out.
The first frame's budgets (500 under 16 ms, 2 000 under 20 ms, 10 000 under 40 ms, thread of 1 000 under 16 ms) all pass. The per-post flags (bar focus, more menu, fold, code-block copy)
are written only while true. Regression tests (not ignored): `cold_channel_lays_out_only_the_newest_rows`, `cold_thread_lays_out_only_the_newest_replies`,
`cold_channel_still_jumps_to_the_unread_line`, `drawing_posts_leaves_no_per_post_state_in_egui_memory`, `an_uploading_card_repaints_at_most_every_60_ms`, `load_earlier_stops_at_the_history_cap`.

Review round: estimates are per kind (grouped, files, code, table, preview, reactions) and scaled by what this channel measured; a row keeps the estimate it first got so gaps above the view do not move. The unread-line jump now asks again each frame until the line is 4 points below the top (egui's own gap) and hides the list meanwhile (limit 30 frames). The thread panel has no anchor and was not given the scroll correction. The same-frame correction sits in front of a row that starts above the view (the overlap or hole it leaves is out of sight); the scroll test also runs with every new estimate at 3x and 0.5x and checks that no blank band or overlap appears between rows in view (jolt p95 0.9 pt, max 1.1 pt in all three). Known limit: the first layout of a table makes egui run a second pass, so scrolling up past a new table hitches by one wheel step. An edited row keeps its old height as its estimate until measured. Open: the estimate cache allocates a `String` per unmeasured post once (not per frame) and is refilled after every width change (window drag at 10 000 posts 2.4 ms median); noted on mtl-l6kg.

Not fixed or not verified: mtl-m7zf (switcher cache) and mtl-kom4 (priority lane) were not done. A code block's scroll area and text box and a table's grid keep one small egui entry each per block
viewed (egui private types; 801 entries after 200 channels). The estimate leans low, so the scroll bar is shorter than the
real content until rows are visited. Demo screenshots of `main` and `thread` are byte-identical before and after. Real window (GPU, vsync) not measured.
