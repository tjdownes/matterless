# Performance audit 6: `next` at 4030ed7

**No P1 or P2. No measured frame-time regression since audit 5 (548ef2d), and audit 5's draft findings are fixed.** One new P3 (simplicity, no measurable cost).

**Method:** release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server, Apple Silicon.
- 548ef2d and 4030ed7 were built from `git archive` copies and run alternately, 3 rounds each. Load from other sessions was 3-12: one round was about 1.5x slower for one side and another for both, so treat differences under 50% as noise. The quiet round agrees within 10% in the steady frames.
- New paths were measured with temporary tests added to the scratch copy only (files dialog, Join a team, Server Logs, code blocks). No product code changed.

## Findings

**1. P3: the Threads window still searches the channel list per unread row** (`threads.rs` `threads_ui`, mtl-ft6k). It builds an id map "so there is no search per row", then the archived-channel "Mark read" check does `channels.iter().any(..)` for every unread row. Using the map changed 200 rows / 3,500 channels by 0.00-0.03 ms (noise). A simplicity fix only.

**Existing beads:** binary size (mtl-torq) is now 31.02 MB against 30.56 MB (+0.46 MB, target 25 MB). The files dialog scan (mtl-excq) is 0.46 ms at 500 rows with 3,000 posts loaded.

## Draft change tracking (audit 5 findings 1 and 2)

3,500 channels, `sync_drafts` plus `draft_sync_tick`, ms.

| Server drafts | Apply once | Idle frame | Per keystroke | Send pause | Audit 5 keystroke |
|---|---|---|---|---|---|
| 10 x 200 | 0.06 | 0.000 | 0.002 | 0.000 | 0.01 |
| 50 x 2,000 | 0.28 | 0.000 | 0.014 | 0.000 | 0.18 |
| 500 x 2,000 | 3.2 | 0.000 | 0.12 | 0.000 | 1.8 |
| 500 x 16,000 (262 taken) | 9.4-11 | 0.000 | 0.15-0.28 | 0.001 | 13 |
| 100 x 262,000 (16 taken) | 8.4-9.0 | 0.000 | 0.10-0.12 | 0.001 | 31 |

- The 4 MB cap on taken draft text works ("taken" column).
- 50, 200 and 500 unsent drafts each queue 4 writes per tick (were 50, 200, 500).
- From the code, not measured: a tick still walks the whole `waiting` map (at most one entry per unsent draft) to find the next wake. Server copies held back as "too long for one box" are outside the 4 MB cap; their count and size are bounded by the fetch (500 x 256 KiB), and reaching that needs a hostile server.

## Long lists (`kit::list_row`)

A child `Ui` is now made for every row, in view or not.

| List | Rows drawn | Steady frame |
|---|---|---|
| Threads window, 25 / 200 rows, 800 channels | all | 0.33 / 0.64 ms |
| Threads window, 200 rows (the cap), 3,500 channels | all | 0.82-0.87 ms, 1.0-1.35 under load (audit 5: 1.96) |
| Files dialog, 50 / 500 rows (the cap) | all | 0.20 / 0.31 ms |
| Join a team, 200 rows (the cap) | all | 0.23 ms |
| Browse channels, 5,000 rows | in view | 0.32 ms (548ef2d: 0.33) |
| Details, members | in view | 0.32 ms (548ef2d: 0.33) |

The Threads window no longer culls, and does not need to at its 200-row cap. The Scheduled list was not re-measured (mtl-h4ma).

## Admin screen

- All 18 admin demo scenes: 0.07-0.10 ms steady, opening frame at most 1.6 ms, no repaint when idle.
- Server Logs, 200 and 5,000 lines of up to 2,000 characters: 0.13-0.14 ms steady, first frame at most 3.6 ms. The table builds only the rows in view.

## Rendering

500 posts, the newest 1 or 20 replaced by a code block of 2,000 or 16,000 bytes: 0.29-0.49 ms per steady frame. The app's own highlighter (Go) costs the same as the built-in one (Rust) and as no language; its result is cached while on screen.

## Healthy (quiet round, 548ef2d / 4030ed7)

| Case | Result |
|---|---|
| Steady frame, 10,000 posts | 0.96 / 0.96 ms |
| Window drag, 10,000 posts, median / max | 2.2 / 4.2, 2.2 / 4.5 ms |
| Thread of 3,000 replies adds | 0.21 / 0.22 ms |
| Sidebar, 3,500 channels | 0.29-0.32 ms both |
| Quick switcher, 3,500 channels | 0.86 / 0.82 ms (base frame 0.26) |
| Memory, 10,000 posts | 45 / 45 MB |
| egui entries after 200 channels | 802 / 802 |
| Events | about 5-6 microseconds each, both |
| `App::new`, large first frame | 0.2-0.3 ms, 4.1-5.3 ms both |

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met for the steady frames measured. Applying 500 x 16,000 server drafts costs one 9-11 ms frame. Loaded rounds showed single outliers (up to 38 ms) on both commits |
| Idle asks for no repaint | Met: `perf_scenes_idle` passes on all 74 scenes |
| Explicit bounds | Thread rows 200, file rows 500, join list 200, log lines 5,000, taken draft text 4 MB |

**Request volume** (from the app's queue) is unchanged: 5 commands on a first channel switch, 9 in 10 idle minutes, 4 presence polls in 300 s of sidebar idle. From the code, the new requests are one-off: sign-in options only when single sign-on is clicked, a held thread read mark on a team switch, and a re-read of the team when the reply-threads preference changes.

## Not measured
- A real window, GPU, vsync, whole-app memory or CPU; a real server or network.
- Admin tables and pages with large real data (50-row Users/Teams/Channels pages, All Settings, permissions).
- The Linux sign-in window process, and single sign-on itself.
- Click-to-load images in messages, custom emoji and bookmarks (unchanged paths, audit 5).
- Thread count at run time; Windows and Linux.
