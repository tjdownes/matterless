# Performance audit 13: release 0.6.2 (9323f2df, against v0.6.1)

**No P1, no P2. Two P3s.** The new dialog look costs hundredths of a millisecond per frame, no dialog asks for a repaint while idle, and the standard benchmarks did not move. The binary is 27.36 MB, 529 KB more than v0.6.1.

**Method:** release build, headless (`main_ui` plus tessellation), no window or GPU, `MATTERLESS_NO_KEYCHAIN=1`, scratch HOME, no server.
- Scope: v0.6.1..9323f2df, mainly the dialogs (spec 080), Settings, scroll fade, growing dialogs and the viewer's zoom.
- v0.6.1 was built again and measured in the same sitting, head and base in turn: the README's `perf_*` set and the dialog tests 3 times, the others once or twice. 1-minute load about 3.5-4 for those runs, about 6-7 for the idle runs on head (repaint requests do not depend on load).
- Temporary tests (dialogs at three window sizes, tied questions over 10,000 posts, an older page arriving, the viewer's large decode) ran in copies of both trees in the session's scratch folder. The repository's sources were not touched.

## Findings

**1. P3, budget: `src/settings.rs` is 1,699 lines** (budget: about 1,500; 1,553 at v0.6.1)
- Smallest fix: move the Settings window (`show`, `rail`, `node`, `preview`, about 130 lines) and its tests to their own file.

**2. P3: the binary grew by 529 KB in one patch release** (26,829,056 to 27,357,920)
- All but about 40 KB is code (`__text` +487 KB). The macOS dependency tree is the same as at v0.6.1, so it comes from the app's own code or how it is compiled; which part was not measured (the binary is stripped).
- 2.64 MB is left under the budget. No change asked for now; find where it went (`cargo bloat`) if the next release grows as much.

## The new work

| Case | v0.6.1 | Now |
|---|---|---|
| Settings open over 500 posts, steady | 0.24-0.25 ms, 352 shapes | 0.26-0.29 ms, 384 shapes |
| Settings, opening frame | 1.6-1.7 ms | 2.0 ms (2.8 once, first in the process) |
| Settings over 10,000 posts, steady / worst opening | 0.50-0.52 / 1.74-2.02 ms | 0.51-0.52 / 2.41-2.47 ms |
| Delete question tied to its message, 10,000 posts, steady / worst opening | 0.48-0.50 / 0.67 ms | 0.49 / 1.11 ms |
| Other large dialogs (admin, saved, browse, DM, switcher, emoji picker, details), steady | 0.07-0.36 ms | 0.07-0.35 ms |
| Details, 5,000 members, screen reader off / on | 0.29 / 0.89 ms | 0.30 / 0.91-0.94 ms |
| Older page of 60 arriving at the top, 500 / 2,000 posts | not measured | one frame of 1.0-1.2 ms in two passes, then 0.25-0.35 ms |

- A tied dialog runs one extra layout pass when it opens (`tether::want`), once.
- **Idle:** 30 dialog scenes at 1280x800, 720x560 and 460x600, unfocused, 300 frames each after 2 s: no repaint asked and no extra pass. All 92 demo scenes: only the splash is continuous (as before); `priority2` and the profile cards wake on their timers; focused text boxes blink as at v0.6.1.
- **Bounds:** the new temporary egui entries are a few per dialog id (35 against 30 with Settings open). The sharp copy has one thread per sign-in, cancels what the viewer left, holds one picture of at most 4096 x 4096 (64 MB texture) and drops it with the viewer.
- **Sharp copy**, 4096 x 4096 JPEG: decode 27 ms and conversion 11 ms, both off the UI thread; process memory 61 to 191 MB while both copies are held (one is freed after). Asked only on zooming in.
- **Requests:** unchanged counts (channel switch 5, 10 idle minutes 9, sidebar 500 DMs 4 in 300 s, reconnect 14). The viewer adds at most two downloads (original, else preview) per picture zoomed.

## Standard benchmarks

| Case | v0.6.1 | Now |
|---|---|---|
| Steady frame, 500 / 10,000 posts | 0.20-0.21 / 0.45-0.46 | 0.20-0.21 / 0.45-0.50 |
| Window drag, 10,000 posts, median / worst | 1.27 / 2.31-2.33 | 1.27-1.30 / 2.35-2.43 |
| Cold first frame, 10,000 posts | 5.6-5.7 | 5.6-6.1 |
| Thread of 3,000 replies, steady | 0.36-0.37 | 0.35-0.37 |
| Sidebar, 3,500 channels | 0.23-0.24 / 0.22 | 0.24 / 0.22 |
| Screen reader, 500 / 1,999 posts | 1.23 / 2.54 | 1.25 / 2.58 |
| Files window, 5,000 rows, 3,000 posts | 0.35-0.36 | 0.36 |
| Busy channel, a message every frame, median / max | 0.38 / 0.72 | 0.38 / 0.67 |
| First read of 500 drafts of 16,000 | 12.5-15.0 | 12.7-15.2 |
| Memory, 10,000 posts | 44 MB | 45 MB |
| `App::new` / first sign-in frame / large first frame | 0.2 / 0.6 / 3.4-3.6 | 0.2 / 0.6 / 3.5-3.6 |

(ms unless said.) `perf_drafts` with 100 drafts of 262,000 characters (none taken) takes 23.7-25.5 ms once on both, as at audit 10. One first run of the `pdf` scene had an opening frame of 155 ms; the six runs after it, on both versions, took 10-21 ms (taken to be the first start of a freshly built helper, not checked).

## Audit 12's findings

| Finding | Now |
|---|---|
| 1. P3: only 200 listed files asked about after burn on read came on | Fixed: one request for each 200 (`files.rs` `check_posts`) |
| 2. P3: all loaded messages searched once for every file | Fixed: one pass with a set and a map |
| 3. P3, Linux: the close button can wait 1 s for each tray icon cut off | Code unchanged (`tray.rs` `icon_answers`) |

## Binary

| Release files (stripped, macOS arm64) | v0.6.1 | Now |
|---|---|---|
| matterless | 26,829,056 | **27,357,920** |
| matterless-pdf | 5,513,872 (audit 12) | 5,513,872 |
| matterless-latex | 2,842,912 (audit 12) | 2,842,912 |
| video-helper | 440,240 (audit 12) | 440,240 |
| matterless-signin | 302,688 (audit 12) | 302,688 |

## Against the budgets

| Budget | Result |
|---|---|
| Frame under 8 ms, never over 16 ms | Met in the large state (the draft read above is far beyond it and unchanged) |
| Idle asks for no repaint | Met |
| Explicit bounds | Met |
| Binary under 30,000,000 bytes | Met: 27,357,920, 2.64 MB spare |
| No file over about 1,500 lines | **Not met:** `settings.rs` 1,699 (finding 1); `perfbench.rs` 1,616 and `offline_ui.rs` 1,537 are little over |

## Not measured or not read

- The app in a real window: GPU, the upload of the 64 MB sharp texture (it happens on the UI thread's frame and could pass 16 ms), the fill cost of the veil, glow, fade and larger shadow, animation smoothness, CPU when idle or hidden.
- A real server: the sharp copy's download, search and status answers.
- Growing dialogs with very large lists (search results, edit history, 5,000 team members or emoji): their list code was read in the diff, only small demo lists were run.
- The older-page frame was not compared with v0.6.1. Windows and Linux.
- Function length and complexity budgets: left to the Ponytail audit.
