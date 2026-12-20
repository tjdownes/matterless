# Performance audit, 2026-12-20

Branch `chore/perf-audit-2026-12-20`, cut from `next` at c947df0. Report only: no file under `src/` was changed. Extends
`2026-12-20-ponytail-audit.md` (the "ponytail audit"); things it already found are referenced, not repeated.

**What this repo does:** matterless is a native Mattermost desktop client (Rust, egui). The UI runs on the main thread and redraws the
whole window each frame it is asked for; one ordered worker thread plus a small pool make the REST calls; one thread holds the WebSocket.
**Load assumed:** one person, a large server: 300 channels + 500 direct messages (avatars, presence), busy channels (500 posts held by
default, thousands after repeated "Load earlier"), threads with hundreds of replies, files and pictures in messages.

## Method, and how far to trust the numbers

- **Machine:** Apple M5 Max, macOS (Darwin 27.2.0), rustc/cargo 1.98.0 (Homebrew). `--release` with the default profile unless said.
  Other sessions were running on the machine: **run-to-run swings of up to 2x happened** (one of three runs is clearly slower in many
  rows). Every frame number below is the **median of 3 full runs, with the range in brackets**. Treat anything under 30 percent as noise.
- **Frame harness (headless, no window, no GPU):** a throwaway `#[ignore]` test builds the real `App` (the same `App::new`), fills it with
  synthetic state and calls the real `main_ui` through an `egui::Context` at 1280x800, then tessellates. It never contacts a server (server
  address stays empty; `HOME` was moved to an empty folder and `MATTERLESS_NO_KEYCHAIN=1`). Time is `Instant` around `run_ui` +
  `tessellate`. It does **not** include GPU upload or drawing.
- **Synthetic state:** 300 channels (200 public, 100 private) + 500 DMs with names, presence and 40+ unread; 300 avatar textures (64x64);
  posts rotate through 10 shapes (plain, long paragraph, Rust code block, table, mention + channel link + emoji codes + link, Unicode emoji,
  bullet list with a link, image attachment with preview, PDF attachment, three reactions), **each made unique** with its number (an
  earlier run with ten repeating texts let egui's text cache answer most rows and made cold/resize/thread numbers about 2x too good; those
  were discarded); a thread panel with 200/1000/3000 replies; 5 attachment cards (3 done, 2 uploading).
- **Allocations and heap:** a counting `#[global_allocator]` in the test binary (counts and live bytes, also by size class).
- **Profile:** macOS `sample` (1 ms) on a steady loop of 10 000 posts + 200-reply thread, 3 733 frames. That loop used the earlier,
  repeating text, so use its **shares**, not its absolute time.
- **Release profile variants:** same source built with `CARGO_PROFILE_RELEASE_*` environment variables into separate target folders.
- **The harness is not committed** (it needs one `mod` line in `main.rs` and a global allocator for the whole test binary). It is kept at
  `/private/tmp/claude-501/s/891192072953/scratchpad/perfbench-keep/perfbench.rs`; to run it, copy it to `src/perfbench.rs`, add
  `#[cfg(test)] mod perfbench;` after `mod worker;` in `src/main.rs`, then
  `cargo test --release --no-run` and
  `HOME=$(mktemp -d) MATTERLESS_NO_KEYCHAIN=1 target/release/deps/matterless-<hash> --ignored --nocapture --test-threads=1 perf_`
  (`perf_frames`, `perf_memory`, `perf_startup`, `perf_loop` for a sampling profiler).

## Metrics

Frame = layout + tessellation, steady state, milliseconds, 1280x800.

| Scenario | ms/frame, median [range of 3 runs] | allocations/frame |
|---|---|---|
| Sidebar only, 800 channels, no channel open | 1.0 [0.66-1.18] (noisy: not lower than the full frame below) | 7.6k |
| Sidebar 3 500 channels (no channel open) | 3.6 [2.5-3.6] | 34.6k |
| 500 posts (the default cap) + 800 sidebar rows | 0.87 [0.78-1.75] | 8.5k |
| 500 posts, scrolling up | 0.87 [0.87-1.98] | 9.1k |
| 500 posts + thread of 200 replies | 2.8 [2.5-6.2] | 28.5k |
| ... + 5 attachment cards | 2.9 [2.7-6.2] | 28.6k |
| 10 000 posts + 800 sidebar rows | 1.45 [1.43-2.89] | 8.5k |
| 10 000 posts + thread of 200 | 3.8 [3.5-5.4] | 28.5k |
| 500 posts + thread of 1 000 replies | **12.8 [10.4-13.1]** | 106k |
| 500 posts + thread of 3 000 replies | **48 [34-49]** | 302k |
| **Window drag-resize**, 500 posts | **15.7 [9.7-15.9]** | |
| Window drag-resize, 2 000 posts | **56 [39-60]** | |
| Window drag-resize, 10 000 posts | **311 [272-325]** | |
| First frame of a 10 000-post channel (cold) | **262 [258-536]** | |
| Open another 500-post channel (warm app), first frame | 15.9 [13.5-21.5] | 112k in frame 1, 137k in the first 4 |
| ... frames 2-4 of that switch | about 0.7-1.8 (median per frame 0.8-1.1) | |
| First frame ever after sign-in (fonts, glyph atlas) | 26-41 | |
| `App::new` / first login-screen frame (`perf_startup`, 3 runs, not in the run files) | 2.4-7.2 / 1.2-4.4 | |

| Small pieces called directly | Cost |
|---|---|
| `sidebar_lists()` (800 channels) | 0.07-0.12 ms per frame |
| `refresh_known()` (800 names + 800 channels / 5 000 names) | 0.014 [0.012-0.021] / 0.042 [0.041-0.072] ms per frame |
| `channel_posts()` at 10 000 posts | 0.33-0.6 ms per frame |

| Idle repaint (simulated time, no input) | Result |
|---|---|
| Any state without an upload in flight | app asks for no repaint after 1.5-2.5 s (egui's own fades) |
| An attachment card is uploading | repaints at the display rate (Spinner) until the upload ends (never settles) |

| Memory | Measured |
|---|---|
| App data of 500 posts / 10 000 posts | about 4 MB / 12 MB (including 5 MB for 300 avatar textures that the harness keeps) |
| Heap right after the cold frame of a 10 000-post channel | **202 MB**; 111 MB after 30 more frames; about 104 MB is still held after the app's own caches are freed (prepared 2.3 MB, row heights 0.3, posts 3.1, egui widget state 1.4). It sits in 32-64 MB blocks created by the full relayout: **unattributed egui retention (inferred)** |
| `attach::read_file` of a 50 MiB upload | +52.4 MB (one Vec); 3 uploads at once about 157 MB |
| Thumbnail of a 23.5 MB PNG (2800x2800) | +23.8 MB decode, 12 ms; `spawn_thumbnail` first copies the bytes (+23.5 MB) |
| Paste of a 32 MP picture (the limit) | 128 MB `ColorImage` held by the caller + 128 MB RGBA copy; 29 ms RGBA copy + 21 ms PNG encode |
| Paste of 64 MP | refused before any buffer is made by the app (the clipboard image itself, 256 MB, is made by egui first) |
| Worst case of the texture caps from the code | avatars 300 x 96x96x4 = 11 MB; pictures 16 x 1024x1024x4 = 67 MB; animated pictures 4 x 32 MiB = 134 MB; custom emoji 2 MB + 21-63 MB animated: **about 235-277 MB if every cap fills** |

| Build | Value |
|---|---|
| Release binary, default profile | 30.45 MB, 42 s (some dependencies already built) |
| `strip = true` | 24.98 MB (-18 percent), 68 s from scratch |
| `lto = "thin"`, `codegen-units = 1`, `strip` | 22.6 MB (-26 percent), 142 s |
| `lto = "fat"`, `codegen-units = 1`, `strip` | 20.2 MB (-34 percent), 220 s |
| Frame time of the three variants vs default | no difference beyond noise (all within 0.6-1.1 ms at 500 posts) |
| (the previous audit found 25.7 MB in the main checkout; that binary was older) | |

Where a frame goes (sampling profile, 10 000 posts + 200-reply thread; shares of the UI thread, inclusive): `main_ui` 96 percent;
message and thread scroll areas 82 percent; `draw_post` 55 percent (of which egui_commonmark parsing and layout 32 percent);
`chan_row` + `sidebar_row` 13-16 percent; `channel_posts` 9 percent; text layout 5 percent; tessellate 3 percent; `sidebar_lists` 2 percent;
`refresh_known` 0.5 percent; `drain` 0.3 percent. Largest single self-time symbol: SipHash (the default hasher) from the per-frame
`channel_posts` set and the `row_heights` lookups.

## Findings, ranked

Beads are in brackets. Gains are estimates from the numbers above.

### P1: measured jank over 16 ms, or unbounded growth

1. **Any change of the list width clears every cached row height, so every loaded post is laid out again, every frame** (`src/main.rs:4587-4589`;
   cull at `src/main.rs:4592-4594` only skips rows that have a cached height) [mtl-eccr]
   - Triggers: dragging the window edge, opening or closing the thread panel (it narrows the central panel), and the other `row_heights.clear()`
     sites: Load earlier (`main.rs:3485`), the "New messages" line moving (`main.rs:4571`), `pins.rs:157`, `unread.rs:112,151`.
   - Measured: a drag costs 10-16 ms per frame at 500 posts, 39-60 ms at 2 000, 272-325 ms at 10 000; the first frame of a big channel is 258 ms.
     At the default 500 posts the app is already at the 16 ms budget on this fast machine; a laptop 2-3x slower misses it.
   - Fix: on a width change keep the old heights as estimates, and measure only rows that are drawn (they re-insert their true height).
     Worst case is a small jump of the scroll bar. Estimated gain: resize frame back to about 1-2 ms.
   - Likely side effect (inference): the 100+ MB held after a cold frame (finding 6) goes away with it.

2. **The thread panel draws every reply every frame** (`src/main.rs:4338`, a plain `for` over all `th.posts`) [mtl-q3ps]
   - Measured: 200 replies add about 1.9 ms, 1 000 replies about 12 ms, 3 000 replies about 47 ms (roughly linear, 10-16 microseconds per reply, because
     egui_commonmark parses and lays out each markdown reply every frame). `api::thread()` is not paged, so the count has no bound.
   - Fix: use the same row-height cull as the channel list (move it into one helper both lists call). Gain: bounded by what is visible.

### P2

3. **The sidebar is not culled and is re-sorted every frame** (`src/main.rs:2234` `sidebar_lists`, `src/categories.rs:940` `chan_row`) [mtl-n1ts]
   - Measured: 0.7-1.0 ms at 800 channels, 3.6 ms and 35k allocations a frame at 3 500. It is the largest single cost of an ordinary frame
     (nearly the whole 0.87 ms at 500 posts). The avatar request is gated by `is_rect_visible`, the layout is not.
   - Fix: cache the four lists until channels, unread, favorites or presence change; lay out only visible rows (fixed row height).
     Gain: about 0.6 ms at 800, 3 ms at 3 500.

4. **Uploads and pastes keep whole copies in memory** (`src/attach.rs:166`, `:148`, `:306`; `src/worker.rs:779`) [mtl-dmdy]
   - Measured: 50 MiB upload = one 52 MB Vec, up to 3 at once (157 MB); `spawn_thumbnail` copies the bytes again and decodes with a 128 MiB
     allowance, one thread per attached picture with no cap; a 32 MP paste holds 128 + 128 MB for about 50 ms.
   - Fix: stream the upload from the `File` (ureq takes a reader), let the thumbnail thread read the path, feed rows into the PNG encoder.
     Gain: about 150 MB less peak with three uploads.

5. **No 429 handling and a flat 3 s WebSocket reconnect** (`src/api.rs:1167`, `:382`) - already filed from the previous audit [mtl-7m9]; this
   audit adds: a rate-limited server is hit by 5 sequential presence POSTs a minute per client at 500 DMs (`src/api.rs:445`, 100 ids each).

### P3

6. **"Load earlier" has no ceiling** (`src/main.rs:3486`, `:4692`: `post_cap = usize::MAX`; 60 posts a click) [mtl-0v55]. 10 000 posts hold
   about 12 MB of data but 104-111 MB of heap after the full layout (inferred to be egui buffer growth; peaks at about 220 MB). Fix the relayout first;
   then cap what is held (for example 3 000, dropping the side the user is not looking at).

7. **A running upload keeps the app repainting every display frame** (`src/composer.rs:100` asks for 33 ms, and the `egui::Spinner` drawn at
   `composer.rs:93` calls `request_repaint` itself in egui 0.38.1 `spinner.rs:40`, so the real rate is the display rate) [mtl-8ztp]. Cost is one
   full frame per refresh (roughly 5-15 percent of a core here at 60 Hz, more with a thread open; estimate); a stuck upload does it for up to
   `STUCK` = 660 s (`attach.rs:86`). Fix: draw the card without `Spinner` (the moving bar alone, repainted every 66 ms).

8. **`channel_posts` rebuilds a `HashSet` of root ids every frame** (`src/posts.rs:42`, used at `src/main.rs:4567`, `src/unread.rs:110`) [mtl-l6kg].
   0.33-0.6 ms at 10 000 posts (not measured at 500; it scales with the count). The row loop is also O(loaded posts) (10 000 posts: 1.45 ms against 0.87 ms at 500).
   Compute when posts change; find the first visible row from a running sum of heights.

9. **Release profile** [mtl-a6b, comment added]: add `strip = true` (-18 percent size, no cost). Thin LTO + `codegen-units = 1` gives -26 percent at
   2.1x the build time of the strip-only build (142 s against 68 s); fat LTO -34 percent at 3.2x (220 s). No measurable frame gain from any. Keep `panic = "unwind"` (decoders and the worker rely on
   `catch_unwind`; `abort` would make every decoder panic fatal).

10. **`refresh_known` (finding 5 of the previous audit) is not worth a change**: 0.014 ms at 800 names, 0.042 ms at 5 000, 0.5 percent of a
    frame in the profile [mtl-51a, comment added; suggest P4]. `drain` was 0.3 percent with an empty queue.

**The markdown question (task item 7):** `prepared` (`main.rs:626-650`) caches only the rewritten text, keyed by post id and `known_gen`.
`egui_commonmark` parses that string with pulldown-cmark and lays it out for every drawn row every frame (32 percent in the profile; it is
what makes finding 2 expensive); epaint caches the galleys. In the channel list culling limits this to the visible rows (the list's share was not measured on its own). It matters only where nothing is culled (finding 2). `prepared` and `guard` are bounded (cleared at 4 000
links and at every channel switch).

## Request volume (from the code, nothing was sent)

- **Sign-in** (about 20-30 REST calls plus one per avatar shown): login or token check, `me`, `teams`, `teams_order`, `config/client`;
  then on `Evt::Teams` (`main.rs:3407`): `Flags`, `Favs`, `Prefs`, admin access, `Recent`, `CustomEmoji` (1 to 10 pages of 200),
  `Channels` for the first team; on `Evt::Channels`: one `Users` POST for up to 500 unknown DM partners (batched once a frame by
  `flush_lookups`), `Cats`, the slash-command list (`after_channels`); then `Read` + `Posts` for the restored channel; presence 5 POSTs
  (500 ids in chunks of 100); avatars at most 20 new requests a frame, only for rows on screen, on one media thread; the WebSocket connect.
- **Channel switch:** 2 calls (`Read`, `Posts`, `main.rs:2540-2541`) plus pictures for new authors and files; the open channel's
  `prepared`/`guard` caches are dropped (about 13-21 ms of layout for the next frame, see metrics).
- **Steady state:** presence poll 5 POSTs a minute (`main.rs:4731`, coalesced by `bg_once`), other-team unread every 60 s when 2+ teams
  (`teams.rs:276`), threads list refetch at most once per `REFRESH_EVERY` after events, channel list at most 1 a second after channel events.
  No per-frame or per-event spawn remains in `main.rs`; the previous audit's 61 `thread::spawn` sites in `handle` are now the bounded pool
  (`worker.rs:46`: 6 threads, queue 256, a full queue answers with an error).
- **Retry loops:** the WebSocket loop retries forever with a flat 3 s sleep, no jitter (`api.rs:1167`); picture fetch retries once after
  1 s except for a 4xx other than 401/403/408/429, and `is_client_error` excludes 429 so a rate-limited picture is retried once without reading `Retry-After`
  (`mediathreads.rs`, `api.rs:382`); no other loop was found. Presence and typing pings are coalesced (`STATUSES`, `TYPING`).
- **Per event:** every worker event calls `request_repaint` (`worker.rs:31`), so a busy channel of 50 events a second is 50 frames a second
  (about 1 ms each: a few percent of a core). Reasoned, not measured.

## Threads and queues

| Where | Count and cap | Ends |
|---|---|---|
| UI | 1 | process exit |
| Ordered worker (`main.rs:1559`, `worker.rs:worker`) | 1, unbounded `Cmd` channel; inline arms (`Posts`, `Older`, `Thread`, `Channels`, `Users`, ...) can wait up to 30 s each (agent timeout `api.rs:340`), so a slow call delays later inline commands (mtl-st1q covers sign-in) | when `App` drops its sender (process exit) |
| Background pool (`worker.rs:62`, `POOL`) | 6 threads, queue 256 (`try_send`), jobs for a signed-out session are skipped unrun | never (global static); exits with the process |
| WebSocket (`worker.rs:256`, `api.rs ws_loop`) | 1 per session | checks `stop` between attempts and on a 30 s read timeout; connect 10 s per address; at most about 35 s after sign-out |
| Media loops (`mediathreads.rs:109`): avatars, pictures, video posters, emoji | 4 per session, each an unbounded `Key` queue (fed at most 20 avatars a frame; files once each, `Loading` state) | when `Session` is dropped its senders close, or `stop` is seen on the next key; a call in flight (30 s) finishes first |
| Direct-picture pool (`mediathreads.rs:70`) | 3 | same |
| Video play thread (`mediathreads.rs:41`) | 1 per session, newest request wins | same |
| Upload (`worker.rs:779`) | one per upload, at most 3 at once (`attach::IN_FLIGHT`, reserved in the UI) | end of the upload (timeout 600 s) |
| Thumbnail (`attach.rs:154`) | one per attached picture, **no cap** (each up to 24 MB + decode) | end of decode |
| Save file (`worker.rs:492`) | one per download; the UI allows 4 | end of download (timeout 600 s) |
| Picker / paste (`attach.rs:281,308`) | one per pick or paste | when done |
| Startup sweep (`main.rs:1561`), notification worker (`notify.rs:322`, 1), notification waiters (`notify.rs:383`, a few, claimed from `SLOTS` with a time-to-live), child reaper (`files.rs:254`), video helper reader/writer (`video.rs`, a few per helper process) | small, fixed or bounded | when done |

Spawn sites outside tests: about 22 (the previous audit counted 74).

## What is healthy

- **A normal frame is cheap:** 0.9 ms (800 channels, 500 posts), which is 5 percent of a 60 Hz budget on this machine; scrolling a long
  channel costs the same as standing still; opening a channel is 3-4 frames of work, not seconds.
- **Idle is idle:** with no upload, the app asks for no repaint within 2.5 s of the last input (checked in every scenario); the `request_repaint`
  sites (37 of them) are all event- or condition-driven. `refresh_known` and `drain` are not hot (0.5 and 0.3 percent).
- **Caches are bounded:** avatars 300, pictures 16, animated 4, emoji textures 128, `prepared` + `guard` cleared at 4 000 links, per-channel
  caches cleared on switch and sign-out; worst case of all texture caps is below 300 MB and needs every cap full at once.
- **Hostile-input memory is capped:** upload 50 MiB, decode limits per kind (`media.rs`), paste refused above 32 MP before any buffer is made
  by the app, thumbnails 24 MiB + 128 MiB allowance. Peak per operation was measured above.
- **Request pressure is modest:** about 5 presence POSTs a minute, one `Read` + `Posts` per channel switch, avatars only for visible rows,
  typing/presence pings coalesced, pool and queue bounded.

## Recommended performance budgets

| Budget | Now |
|---|---|
| Ordinary frame (800 channels, 500 posts) under 4 ms; same at 10 000 posts under 6 ms | 0.9 ms; 1.5 ms |
| Window-drag frame at 2 000 posts under 8 ms; at 500 posts under 4 ms | 56 ms; 16 ms (**fails**) |
| Thread panel at 3 000 replies under 2 ms over the base frame | 48 ms (**fails**) |
| Sidebar at 3 500 channels under 1 ms | 3.6 ms |
| First frame of a channel switch (500 posts) under 16 ms; later frames under 2 ms | 13-21 ms; 0.7-1.8 ms |
| Idle repaints: none later than 3 s after the last input and with no upload running | met (not met while uploading) |
| Extra memory per upload under 8 MB; per paste under 2x the picture | 52 MB; 2x ColorImage + RGBA |
| Heap with 2 000 posts open under 40 MB; hard cap on loaded posts | unbounded; 111 MB at 10 000 |
| Release binary under 25 MB (`strip = true`) | 30.45 MB |
| Allocations per idle-ish frame under 5k (sidebar rows and message rows cached) | 8.5k |

Re-run the harness (above) before and after each fix; the P1 beads should end with the resize and thread rows green.

## Not measured

- Real window start-up (winit, wgpu/Metal), GPU time, texture upload cost: the harness is headless. Only `App::new` (2-7 ms) and the first
  CPU frames were timed.
- The real event loop (`logic()` while hidden, wake-ups from the worker) and real idle CPU: idle is reasoned from `request_repaint` sites
  and measured as "egui asks for no repaint".
- Real decodes on the media threads (GIFs, pictures from a server): texture totals are computed from the caps, not measured.
- Any network timing, a real server, 429 behaviour, reconnect storms: from code only.
- The 64 MP paste's own buffer: egui creates the 256 MB `ColorImage` before the app can refuse it.
- Linux and Windows. Slower machines: numbers scale by an unknown factor; the budgets above are for this one.
- No sampling profile was taken with the final unique-text data (the profile shares come from the earlier loop); `cargo flamegraph` and
  `samply` are not installed, so macOS `sample` was used.

## Fixes (2026-12-20, branch `fix/perf-p1`)

Headless harness now committed (`src/perfbench.rs`, see `README.md`); numbers are medians in ms/frame, release, M5 Max, before = `next` at d4ccb43 and after = this branch, measured in the same sitting.

| Scenario | Before | After |
|---|---|---|
| Window drag, 500 posts | 10.3 (max 14.0) | 0.88 (max 1.2) |
| Window drag, 2 000 posts | 42.8 (max 52) | 0.99 (max 2.2) |
| Window drag, 10 000 posts | 219.8 (max 239) | 1.79 (max 11.9) |
| First (cold) frame, 10 000 posts | 260 | 285 (unchanged: nothing is cached yet; not part of mtl-eccr) |

**mtl-eccr (finding 1):** `Heights` (`src/rowcache.rs`) keeps the measured heights across a width change as estimates; rows near the view (120 pt during a drag, 400 pt otherwise) measure themselves again. The first visible post is the anchor: when rows above it change height, the scroll offset is corrected on the next frame. The other `row_heights.clear()` sites that fired on a moving unread line and on "Load earlier" now remove only the rows whose height really changed. Known limit: an estimate is the height at the old width, so the scroll bar length is approximate until rows are visited.

**mtl-q3ps (finding 2):** the thread panel uses the same `Heights` cull (`src/rowcache.rs`); `Client::thread` pages 200 replies at a time (`perPage`, `direction=down`, `fromPost`, `fromCreateAt`), keeps the root and the newest 999 (`THREAD_CAP`) and at most 50 pages are read; the panel shows **Load earlier replies** when something was left out (cap +1 000 per click), or a note when the page limit was hit and the newest replies are missing. Paging is judged on the raw page length and deduplicated by id, so servers that ignore the paging parameters or repeat the cursor post end the read after one extra request; answers for a stale cap are ignored. While a screen reader is connected the sidebar and the lists of under 2 000 rows are drawn in full (culled rows are not in its tree).

| Scenario (500 posts + thread) | Before | After |
|---|---|---|
| 200 replies, steady frame, thread adds | 1.89 | 0.14 |
| 1 000 replies | 11.25 | 0.17 |
| 3 000 replies | 34.0 | 0.24 (frame total 1.03) |
| First frame with 3 000 replies | 122 | 79 (all rows are measured once; with the fetch cap a real thread is at most 1 000 rows: 27 ms) |

Known limits: not verified against a live Mattermost server (the paging behaviour is from the API docs); a thread of more than about 10 000 replies shows a note that the newest could not be loaded; every refetch re-reads all pages (bounded at 50 requests).

**mtl-n1ts (finding 3), partly done:** `chan_row` (`src/categories.rs`) replaces a row more than one row height outside the visible clip by a same-sized gap (fixed `sidebar::ROW_H`), in both the plain and the category sidebar; fold animation (`motion::collapse`) and the avatar request gate are unchanged. Sidebar only, 3 500 channels: 3.38 ms before, 0.91 ms after. **Not done:** caching `sidebar_lists` by a generation counter. The sorted lists depend on channels (`chan_rev` exists), names, favorites, unread and the unread setting, and only the first has a counter; a hash of all of them per frame would cost about as much as the re-sort, so it needs counters at every mutation site (follow-up; the remaining ~0.9 ms is mostly that re-sort plus 4 vectors of cloned labels). The bead stays open.
