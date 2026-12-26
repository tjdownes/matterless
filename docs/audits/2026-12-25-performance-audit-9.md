# Performance audit 9: `next` at f8b0820

**No P1. One regression: the first read of synced drafts takes 9 times as long as before when there are many long ones (76 ms for 500 drafts of 16,000 characters).** Ordinary frames take 20-50% less time than at the last audit (with a screen reader 3-8%), and the binary is 26.3 MB against 32.5. Three new P3s.

**Method:** as audit 8. Release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, Apple M5 Max.
- Base: 0cca50e, the last commit that touched audit 8's report (28b7fc0 plus the fixes of its findings). Both versions were built here and every `perf_*` benchmark was run 5 times on each, alternating, from 21:43 to 21:46. Numbers are the median of the 5 runs, with the range where it matters.
- Load (1 minute) at the start of each run: 2.2-2.7. The 5 minute average fell from 5.5 to 3.9: builds had just ended. Audit 8 ran at a load of 8-16, so its numbers are only a rough comparison.
- The new version is built with fat LTO and one codegen unit, the base is not (PR 131). The two effects, build and code, were not separated. PR 131 measured about 10% for the build alone.
- Four small benchmarks are new: `perf_reconnect`, `perf_search`, `perf_form_menu`, `perf_named_channels` (`src/perfbench.rs`) and `perf_pdf_text` (`src/pdf_view.rs`). They have no base number.

## Findings

**1. P2: the first read of the server's drafts is up to 9 times slower** (`merge3.rs`, `merge`, called from `draftsync.rs:676`; mtl-v0br)

| Drafts read at once | 0cca50e | f8b0820 |
|---|---|---|
| 50 of 2,000 characters | 0.24 ms | 1.2 ms |
| 500 of 2,000 | 2.95 ms | 11.5 ms |
| 500 of 4,000 | 4.9 ms | 21.8 ms |
| 500 of 16,000 (262 fit) | 8.5 ms | 76.4 ms (75.7-79.2) |

- On the first read every box is empty and no earlier version is known. `merge` then counts all words of the server's text twice before it takes it. One such call with 16,000 characters takes 0.11-0.26 ms (temporary test); with an empty text as the known start it takes nothing. 500 calls explain most of the 76 ms.
- It is one frame per team opened. By the README's rule (over 16 ms) this would be a P1. It is a P2 because it needs hundreds of long drafts; 50 cost 1 ms.
- Fix: in `merge`, when one side is empty and there is no base, take the other at once.

**2. P3: the summary after a reconnect searches all channels once per channel** (`notifprefs.rs:311` and `:326`; mtl-pr1r)

| My channels in the open team / in other teams | Member list | List of other teams |
|---|---|---|
| 800 / 0 | 0.9 ms | 0 |
| 3,500 / 5,000 | 16.5 ms | 20.9 ms |
| 5,000 / 5,000 | 33.9 ms | 27.8 ms |

- On the UI thread, once per reconnect. Over 16 ms, but P3: it needs thousands of channels, ten times the budget state.
- Fix: one map from channel id to channel, built before the loops.

**3. P3: PDF search makes slow frames in a text-heavy file** (`pdf_view.rs:194`; mtl-7acs)
- Each answer of the helper (up to about 4 MB) is turned into searchable text between two frames: 16.4 ms (16.1-16.8) for 210 pages of 1,000 words, once per answer until 32 MB are kept. An ordinary document is one much smaller answer.
- Fix: build the text on the thread that reads the answer.

**4. P3: messages that name a channel I am not in copy all known names** (`post_view.rs:168`, a noted shortcut; mtl-hmae)
- With 5,000 names and 3,500 channels: first frame 7.0 instead of 2.6 ms, and the frame after each newly known name 6.7 instead of 1.3 ms. Under the budget, but close.
- Fix: pass the message's own names beside the known ones instead of in a copy.

**Fixed here, in the benchmark only:** `perf_scenes_idle` failed in all 5 runs, because the new scene `cardadd` shows the profile card, which is redrawn every 30 s on purpose. It is now on the list of allowed scenes, like `card`, and the benchmark passes.

## Benchmarks

Milliseconds unless noted. "Audit 8" is its number for 28b7fc0; "-": not in its report, or no such benchmark then. Differences under about 5% are noise.

| Case | Audit 8 | 0cca50e now | f8b0820 now |
|---|---|---|---|
| Steady frame, 500 posts | 0.24 | 0.26 | 0.20 |
| Steady frame, 10,000 posts | 0.91 | 0.95 | 0.47 |
| Window drag, 10,000 posts, median / worst | 2.01 / 3.52 | 2.04 / 3.61 | 1.30 / 2.29 |
| Cold first frame, 10,000 posts | - | 7.0 | 5.6 |
| Cold channel, 500 / 2,000 posts | - | 5.1 / 4.8 | 5.1 / 4.1 |
| Thread of 3,000 replies, steady / first | 0.44 / - | 0.45 / 2.5 | 0.36 / 2.3 |
| Screen reader, 500 / 1,999 posts | 1.32 / 2.66 | 1.36 / 2.71 | 1.25 / 2.64 |
| Sidebar, 3,500 channels | 0.28 | 0.30 | 0.24 |
| Sidebar, 500 DMs, 300 s idle | - | 4 requests | 4 requests |
| Threads window, 200 rows, 3,500 channels | 0.79 | 0.80 | 0.71 |
| Quick switcher, 3,500 channels, steady | 0.78 | 0.75 | 0.35 |
| Other dialogs, steady / worst opening frame | - | 0.26-0.32 / 1.2 | 0.21-0.26 / 1.6 |
| Saved posts, 500, typing, median / worst | - | 0.48 / 1.37 | 0.43 / 1.25 |
| Message box, 5 cards | - | 0.27 | 0.21 |
| Motion: worst frame opening a thread | - | 1.95 | 1.72 |
| 1,000 priority and burn-on-read posts | - | 0.30 | 0.22 |
| Drafts, 500 x 16,000, applied once | 8.6 | 8.5 | **76.4** |
| A key press with 500 drafts | - | 0.114-0.133 | 0.001 |
| Live events, each | 5.0 µs | 5.1 µs | 4.3 µs |
| Channel switch / 10 idle minutes | - | 5 / 9 requests | 5 / 9 requests |
| Memory, 10,000 posts, run alone | - | 46 MB | 44 MB |
| Kept UI state after 1 / 10 / 40 channels | - | 27 / 63 / 182 | 29 / 65 / 184 |
| LaTeX, typical formula, median / start of the helper | 0.10-0.14 / 1.8-3.9 | 0.126 / 2.2 | 0.130 / 6.3 |
| `App::new` / large first frame | 0.2 / 4.3 | 0.2 / 3.9 | 0.2 / 3.6 |
| Demo scenes (79 / 90), worst steady frame | - | 0.20 | 0.19 |
| Draft merge, 8 KB, worst kind (Chinese) | - | - | 6.1 (one run 6.9) |
| Draft merge, 64 KB, worst kind | - | - | 4.3 |
| Message list, 10,000 posts | - | - | 0.45 |
| Scheduled / Files window, 200 / 500 rows | - | - | 0.54 / 0.39 |
| A waiting job behind slow ones, own lane | - | - | 2 µs |
| GIF of 0.6 MB / largest picture, off the UI thread | - | - | 2.0 s / 113 ms |
| Search window, 60 / 200 results | new | - | 0.42 / 0.56 |
| Typing in it, 200 results, median / worst | new | - | 0.58 / 0.76 |
| Form menu open, 800 / 5,000 people | new | - | 0.11 / 0.59 |
| PDF page of 600 / 20,000 words, hovering | new | - | 0.02 / 0.10 |
| The same, all selected | new | - | 0.12 / 2.24 |
| PDF search, one look at 41 MB of text | new | - | 0.8 |

- The LaTeX helper starts slower (6-7 ms instead of 2) since it closes its own sandbox. That is off the UI thread, and a new process takes over every 200 answers.
- The scenes `pdf` and `pdfzoom` have a slow opening frame (9.6 and 12.9 ms, 182 ms the first time the helper runs). Demo mode draws PDF pages in the frame; the app does it on a thread (by reading).

## Binary

| Release files (stripped, macOS arm64) | Audit 8 (28b7fc0) | 0cca50e now | f8b0820 now |
|---|---|---|---|
| matterless | 32,356,784 | 32,495,376 | **26,299,792** |
| matterless-pdf | 5,835,440 | 5,835,440 | 5,431,248 |
| matterless-latex | 3,227,344 | 3,227,344 | 2,842,896 |
| video-helper | 519,344 | 519,344 | 440,240 |
| matterless-signin | 341,904 | 341,904 | 302,688 |

- 3.7 MB under the budget. Since the slimming in PR 131 (25,192,016 after its merge, from mtl-torq) it grew by 1.1 MB.
- `cargo-bloat` is not installed. Code by crate, summed from the symbols of an unstripped build, against the figures in mtl-torq: the app's own code 5.2 MB (was 4.4), `core` 2.4 (2.1), egui 1.2 (1.1), naga 0.9 (0.9), zune-jpeg 0.7 (0.7). So the growth is mostly the app itself. The older figures may have been counted a little differently.

## What holds (by reading, unless a number is given)

- **Draft merge:** runs only when another device's version arrives and nobody is typing in that box. At most 1 M comparison steps, and word by word only up to 16 KB together; longer texts are looked up as a whole. A 64 KB draft: 2.4-4.3 ms.
- **Reconnect:** 11 commands from the window, the same with 1 or 200 teams (measured). The list of all my channels takes 1 request plus one per 200 channels (at most 25), and is read at most every 10 minutes otherwise. A team's muted channels are asked for once, when a message arrives there. Unread totals: at most every 5 s.
- **Other servers:** still one thread for each; a summary after a reconnect costs that server's member and channel lists.
- **Events:** the queue holds 4,096, then the sender waits. The pool still has 6 threads with 256 jobs a lane.
- **Jump to a message, link previews:** at most 20 pages a click, 3,000 posts held.
- **Forms and suggestions:** the lookup waits for a pause in typing, one request at a time. At most 200 fields and 1,000 choices. The open menu lists all known people in every frame, which is cheap enough (0.6 ms with 5,000).
- **PDF viewer:** 64 MB of pages and their text, 32 MB of searched text plus one answer, 1,000 hits, 5,000 pages, one helper at a time.
- **Admin charts:** at most 32 bars, worked out when the answer arrives. Log lines, matches and plugins are capped.
- **Idle:** no scene asks for a repaint when unfocused, except the splash, the burn countdown (1 s) and the profile card (30 s) (measured). Every `request_repaint` added since the base is a one-off or has a delay: a save in progress 250 ms, an upload 66 ms, a status that ends 1-60 s, a draft's pause 2 s.
- **File saves, videos:** progress is two counters. The last 2 videos are kept, and at most 3 pictures from other sites are fetched at once.
- **jiff:** the message list got no slower; formatting alone was not timed.

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in the large state: 0.47 ms steady, 5.6 ms cold. One-off frames over 16 ms: findings 1, 2 and 3, all with far more data |
| Idle asks for no repaint | Met |
| Explicit bounds | Met in what was read. The list of servers still has no cap, but only the user adds to it |
| Binary under 30 MB | Met: 26.3 MB |
| Startup | `App::new` 0.2 ms, first sign-in frame 0.6 ms, large first frame 3.6 ms. A real start of the program was not timed |

## Not measured or not read
- The app in a real window: GPU, vsync, CPU time while idle, thread count, real memory use, real start time. Audit 8 measured those; this audit was told not to open a window.
- Any server, real or fake: request counts are the commands the window sends, and the requests behind them were read in the code. The cost of other servers' connections was not measured again.
- Playing video and sound, including the fixes of audit 8's two P1s, and spell check: no benchmark covers them.
- The real PDF helper: drawing time and memory at high zoom. The PDF numbers use made-up answers.
- Time formatting with jiff on its own, allocations per frame, and links or previews in long lists.
- Drafts of 64 KB, 500 at once (the server's list may hold that): by finding 1 about 0.3 s, not run.
- How much of the faster frames comes from the build settings.
- Read only in part: the diff of `worker.rs`, `api.rs`, `teams.rs`, `teamdlg.rs`, `profile.rs`, `src/admin/` and the helpers' own code. Not read: PR by PR history, tests, packaging, Windows and Linux code.
