# Ponytail whole-repo audit 2, 2026-12-21

Branch `chore/audit-ponytail-2`, cut from `next` at e99011c (the dialog design-system merge). Report only: no file under `src/` was changed.
It extends `2026-12-20-ponytail-audit.md` (the "first audit"); the numbers "F1..F13" below are that audit's findings.

**What this repo does:** matterless is a native Mattermost desktop client (Rust, egui). The UI runs on the main thread; a worker thread plus a
bounded pool do REST calls; one thread holds the WebSocket. Two small helper crates exist (`video-helper`, `url-handler`).
**Load assumed:** one person on one desktop against a big, slow or hostile server (same as the first audit).

## How it was measured (scratch folder, nothing committed)

- `cargo clippy --all-targets --workspace -- -W clippy::cognitive_complexity -W clippy::too_many_lines -W clippy::too_many_arguments -W clippy::type_complexity -W dead_code`
  (37 s). Result: 17 `too_many_lines` and 5 `cognitive_complexity` hits (two of the five are in test code), 0 dead-code, 0 other warnings.
  `too_many_arguments` and `type_complexity`: none.
- `cargo test --workspace`: 578 passed + 10 in video-helper, 6 ignored, 14 s run, 48 s with compile.
- `cargo build --release -p matterless` into a scratch target dir: 42 s clean, about 30 s after touching one file.
- `cargo audit` (0 vulnerabilities, 5 "unmaintained" warnings) and `cargo deny check` with a default `cargo deny init` config in a scratch copy of the
  Cargo files (bans, licenses, sources ok; the only error is the `chrono` unmaintained advisory; 28 duplicate-crate warnings).
- `cargo tree -d`, `grep` for `shortcut:`, `eprintln!`, `#[ignore]`, `allow(`, `use super::*`, helper names.

## Metrics, before (first audit, 8320f47) and now

| Item | First audit | Now | Note |
|---|---|---|---|
| Rust lines, all crates | 27,365 | 37,489 (src 36,645, helpers 844) | +37%, about 25 features |
| `src/main.rs` | 6,478 | 5,034 (tests from line 4,573: 462 lines) | -22%, but still 13.7% of the crate |
| Largest other files | api 1,656; categories 1,373 | api 1,937; categories 1,494; worker 1,069 | api and categories keep growing |
| Source files | 44 modules | 69 files | |
| `App` struct | about 230 fields (`main.rs:2451-2680`) | 175 field lines in 267 lines (`main.rs:328-594`) | counting method differs, still one struct |
| Modules with a top-level `use super::*` (reach private `App`) | 40 of 44 | 26 of 69 (plus 62 `#[cfg(test)]` modules) | better ratio, boundary still missing |
| `App::main_ui` | 991 lines, cc 103 | **1,192 lines, cc 127** (`main.rs:3274`) | worse |
| `App::drain` | 584 lines, cc 105 | **628 lines, cc 106** (`main.rs:2423`) | slightly worse |
| `handle` (worker) | 517 lines (`main.rs`) | 537 lines (`worker.rs:344`) | moved, not split; 55 `bg(` arms |
| Functions over 100 lines | 13 | 17 (16 app, 1 video-helper) | |
| Cognitive complexity over 25, production code | 3 | 3 (`main_ui`, `drain`, and a closure inside `main_ui` at `main.rs:3460`, cc 29) | the other two hits (`api.rs:1705`, `main.rs:4913`) are tests |
| Thread spawn sites | 74 (61 in main.rs) | 24 in all (3 in main.rs) | fixed: F3 |
| Unit tests | 411 | 584 (+10 helper) | |
| Ignored tests | 3 | 6 (3 perf benches, 2 video, 1 network certificate test) | all explained |
| `cargo test` time | 14 s run / 32 s with compile | 14 s run / 48 s with compile | |
| Crates in lock / in normal tree | 641 / 356 | 641 / 357 | flat |
| Duplicate crate families (`cargo tree -d`) | about 9 | 12 in the tree, 28 in `deny` (all targets) | upstream-driven |
| Release binary | 25.7 MB (found, not measured) | **31.7 MB**, no `[profile.release]` | +23% |
| `shortcut:` comments | not counted | 9 (all name their limit) | listed below |
| `eprintln!` | 6 | 9 (3 noise lines in main.rs unchanged) | F13 still open |
| `allow(dead_code)` scopes | 6 | 7 (`admin/confirm.rs:7` is crate-wide for the file) | |
| Vendored crate | | `vendor/egui_commonmark_backend`, 3,086 lines, 160 KB, one patched button | cost low |
| `unsafe` in `src/` | 0 | 0 | |

## First-audit findings: status

| F | Topic | Status |
|---|---|---|
| F1 | `main_ui` / `drain` split | open and worse: mtl-zmt.8, .9 still open |
| F2 | god file, 230-field `App` | in progress: .1 to .5 done (posts, proto, worker, post_view, widgets); .6, .7, .10 open |
| F3 | unbounded spawn, single worker | **fixed**: bounded pool and `bg()` helper (`worker.rs:89-166`), 3 spawns left in main.rs |
| F4 | 429 and reconnect back-off | open (mtl-7m9); `api.rs:445` only stops retrying on 429 |
| F5 | `refresh_known` hashes every frame | open (mtl-51a): `linkguard.rs:17-27` unchanged |
| F6 | glue untested; stale answer after sign-out | open (mtl-3pp.3) |
| F7 | second tier of long functions | open (mtl-9fw), list grew (finding 4 below) |
| F8 | `PostView` built twice, `any_modal` | **fixed** (mtl-zmt.4) |
| F9 | release profile, CI, audit gate | open (mtl-a6b, mtl-ehk); binary grew 23% |
| F10 | duplicate crates, drop `webpki-roots` | answered: not possible, see finding 11 |
| F11 | `video_proto` dead_code allowances | unchanged, decision |
| F12 | `api.rs:1431` complexity 35 | resolved: the 35 is a test function (`api.rs:1705`); no production function outside the three big ones is over 25 |
| F13 | `eprintln!` noise | open: `main.rs:2038, 2054, 4544` |

## Findings (ranked)

### Should fix

1. **`main_ui` and `drain` keep growing** (`src/main.rs:3274` 1,192 lines cc 127; `src/main.rs:2423` 628 lines cc 106)
   - **What this is:** every frame draws the whole window in `main_ui`; `drain` applies every answer from the background threads.
   - **Problem:** 12 times and 4 times the project limit (100 lines, cc 25). Each feature of the last day (priority, burn-on-read, composer,
     sidebar icons, admin shell) added code here; `main_ui` grew 20% while `main.rs` as a whole shrank 22%. These two functions are now the whole
     remaining problem in `main.rs`: about 1,820 of its 4,572 non-test lines (40%).
   - **Fix:** do mtl-zmt.9 and mtl-zmt.8 next, before any other extraction. `main_ui` into `sidebar_panel`, `header_bar`, `message_pane`,
     `thread_pane`, `composer_panel`, `windows()` (the modal list). `drain` into one method per `Evt` family (session, posts, channels,
     media, profile, admin), each returning nothing and taking no UI. Every extraction is a pure move; do one panel per commit and run the headless
     frame bench (`perfbench`) to prove the cost did not move.
   - **If we skip it:** every new feature touches the same two functions; borrow-checker workarounds (clones, `take`) pile up; review gets slower.

2. **`App` is still one 175-field struct that 26 modules open up** (`src/main.rs:328-594`)
   - **What this is:** all state in one struct; modules write `use super::*` and read or write any field.
   - **Problem:** no boundary, so a module cannot be tested without building the whole `App`. Related state is spread out: priority and burn alone
     use `send_opts`, `in_flight_opts`, `parked_opts`, `burns`, `burned`, `act_busy`, `next_send_id` (23 lines in `main.rs`), reset together at
     `main.rs:1044`.
   - **Fix:** mtl-zmt.10: start with the groups that already reset together on sign-out (the line-1044 tuple: a `SendState { opts, in_flight, parked, next_id }`
     and a `BurnState`), then media caches, composer, search. Each struct gets `fn reset(&mut self)` so sign-out is one line per group.
   - **If we skip it:** the "stale answer after sign-out" class of bug (mtl-3pp.3) stays easy to write: every new field must be remembered in the reset tuple.

3. **The state-change glue has no direct tests** (`drain`, `main_ui`, `handle`; open bead mtl-3pp.3)
   - **What this is:** the helpers are well tested (584 tests; `merge_posts`, `apply_reaction`, `Rowcache`, `confirm`, `boot`, `motion`). The
     `match` that connects an event to state is not: `main.rs` carries 21 tests in 5,034 lines. Only `SendFailed` and the sign-out tuple have glue tests.
   - **Problem:** a stale event applying after sign-out then sign-in is an open bug by design of the code, in exactly this untested glue.
   - **Fix:** while doing finding 1, make each `drain_*` family take `&mut State` of its own small struct (finding 2) so a test feeds an `Evt` and
     checks the result. First test: the session generation (mtl-3pp.3).
   - **If we skip it:** the split in finding 1 is done blind.

4. **Second tier of long functions** (all over 100 lines, none has a "why" comment)
   `details.rs:374 details_ui` 220; `main.rs:757 App::new` 204; `dm.rs:189 dm_ui` 194; `post_view.rs:387 draw_post` 181; `channels.rs:384 chans_ui`
   171; `picker.rs:29 show_picker` 159; `main.rs:1804 search_ui` 142; `pins.rs:447 panel` 125; `main.rs:974 sign_out_keeping` 122;
   `main.rs:3460` a 100-plus-line closure inside `main_ui` (cc 29); `video-helper/src/main.rs:247` 104. `icons.rs:89 paint` (196) is one `match` per icon, which is
   fine: add a one-line comment saying so (file `icons.rs:89`).
   - **What this is:** window and dialog functions that lay out, draw and handle clicks in one body (dm, channels and details are the three
     newest and the three longest of the dialog family).
   - **Problem:** same as finding 1 at smaller scale; the new dialog kit (`dialog.rs`, `kit.rs`) removed the frame code, but the body is still one block.
   - **Fix:** mtl-9fw (extend its list). Split by job into "draw list", "draw form", "act on result"; never to make a function shorter only. Leave
     `icons::paint` and `video-helper` alone (comment).
   - **If we skip it:** these are the next `main_ui`.

5. **Worker `handle` is a 537-line `match` that was moved, not split** (`src/worker.rs:344`)
   - **What this is:** one function that answers every `Cmd`, 55 `bg(c, ...)` arms plus the ordered ones.
   - **Problem:** the pool fixed the thread problem (good), but the body is still the F1 shape. Adding a `Cmd` means editing a 500-line function; the
     `fail!` macro hides the per-arm error event.
   - **Fix:** split into `handle_session` (login, resume, logout), `handle_posts`, `handle_channels`, `handle_people`, `handle_admin`; `handle`
     only dispatches by family with a nested `match` on `Cmd`.
   - **If we skip it:** low risk per arm, but it keeps being the biggest merge-conflict spot after `main.rs`.

6. **Release build has no profile, no CI, no audit gate; binary is 23% bigger** (`Cargo.toml` has no `[profile.release]`; no `.github/`)
   - **What this is:** default release settings. Measured: 31.7 MB (was 25.7), clean build 42 s.
   - **Problem:** `cargo audit` today: 0 vulnerabilities, but 5 unmaintained crates (`chrono` is a direct dependency; `ttf-parser`, `zbus_names`,
     `zvariant`, `zvariant_derive` come in through egui/notify-rust). Nothing runs this on a schedule, so a new advisory would not be noticed.
   - **Fix:** mtl-a6b: `[profile.release] lto = "thin"`, `codegen-units = 1`, `strip = true`, keep `panic = "unwind"` (decoder `catch_unwind`); one CI
     file with `cargo test`, `clippy -D warnings`, `cargo audit`, `cargo deny check` with a committed `deny.toml` that lists the five unmaintained advisories
     as reviewed. Measure size and time before and after.
   - **If we skip it:** an exploitable advisory in `image` or `ureq` ships unnoticed.

7. **Six near-copies of "squeeze, clean, cap" for server text** (`text.rs:119 de_name`, `post_view.rs:243 clean_to`, `details.rs:23 one_line`, `embeds.rs:30 plain`,
   `complete.rs:148 short`, `admin/confirm.rs:40 tidy`)
   - **What this is:** each runs `text::clean_name`, drops control characters, collapses spaces and cuts to N characters; they differ in details.
   - **Problem:** the differences are accidents, and some are unsafe: `clean_to` and `one_line` clean the whole string before cutting (only `embeds::plain` caps the input first at
     `max * 4`), so a 10 MB hostile name is fully scanned several times per frame wherever it is drawn uncached. A fix to one (say a new invisible character class) must be
     repeated five times.
   - **Fix:** one `text::one_line(s, max)` (cap input first at `max * 4`, squeeze, `clean_name`, drop control, cut with an ellipsis) and one `text::flat(s)` without squeezing;
     the six call it. `post_view::clean_name/clean_to` become re-exports or are deleted (callers keep working). About -25 lines and one test.
   - **If we skip it:** the next hidden-character bug is fixed in one place and stays open in five.

8. **Two send paths** (`src/main.rs:4108-4117` message box, `src/main.rs:4332-4335` thread reply)
   - **What this is:** both do "if no files and it is a slash command, run it; else `Cmd::Send`". The box path also numbers the send (`send_id`), remembers
     priority/burn options and checks "wait for the burn message".
   - **Problem:** the reply path sends with `send_id: 0` and default options, so a failure restores nothing about options and burn-on-read cannot be used in a thread by
     design, with no comment saying so. A later change to command handling must be made twice.
   - **Fix:** `fn send_post(&mut self, channel, root, msg, files, opts)` holding the command check, the id and the `in_flight_opts` insert; both call it. Add a
     line stating that thread replies carry no options (or pass the options through, which is the better product answer: ask the owner).
   - **If we skip it:** the two paths drift; most likely first symptom is a thread reply that behaves differently from a channel message after the next send feature.

9. **`refresh_known` still hashes every name every frame** (`src/linkguard.rs:17-27`; mtl-51a, open since the first audit)
   - **What this is / Problem / Fix:** see F5. With 5,000 users plus 300 channels this is 5,300 `DefaultHasher` runs per frame. Not re-measured here; the performance
     audit has the sidebar measured but not this. Do it with the `names_gen` counter when touching `drain` (finding 1).

### Nice to have

10. **`admin/confirm.rs` has a file-wide `#![allow(dead_code)]`** (`src/admin/confirm.rs:7`, 190 lines)
    - `Confirm` is built only by its own tests until mtl-b37.5 lands. It is a decision, but the file-wide allow also hides truly dead items added later.
      Replace it with `#[allow(dead_code)]` on the `Confirm` struct and its `impl`, and put the bead id in the comment. (Zero other dead code anywhere: clippy
      with the allow removed from every file is the only thing flagged.)

11. **Dependencies: nothing to drop, one to plan for** (`Cargo.toml`)
    - F10 asked to drop `webpki-roots`. It cannot be done: tungstenite 0.30 only exposes `rustls-tls-webpki-roots` and `rustls-tls-native-roots`; the
      shared feature `__rustls-tls` is private. Choosing `native-roots` would swap one crate for another. Close that part of mtl-zks.
    - `chrono` (17 uses in 8 files, `clock` feature only) is flagged unmaintained (RUSTSEC-2026-0543). Plan a swap to `jiff` or `time` in a quiet week;
      no known vulnerability. The `objc2` 0.5/0.6, `bitflags`, `rustc-hash`, `miniz_oxide`, `syn` duplicates are upstream-driven.

12. **Demo/screenshot harness ships in the release binary** (`src/demo.rs`, 593 lines, `mod demo` is not `cfg`-gated; `perfbench` is `cfg(test)`)
    - It only runs when its environment variables are set, so it is not a hole, but it is dead weight (593 lines of fake data) in every user's binary. Gate it behind a
      cargo feature `demo` used by `tools/screenshots.sh`. Measure the size drop first; it may be small.

13. **`eprintln!` noise** (`main.rs:2038, 2054, 4544`): three "external link ... queued/handled/received" lines are printed on every external link, not only with `MATTERLESS_DEBUG`
    for the first two; gate all on `debug` (one `if` each) or delete.

14. **`video_proto.rs` four `allow(dead_code)`** (lines 40, 52, 92, 103): unchanged decision; move to a shared tiny crate when the helper is next touched.

Smaller items left out: 6 (clippy-clean, only naming and long-line items).

## `shortcut:` ledger (9 comments, each names its limit; none is past its upgrade point)

| Where | Limit | Upgrade when |
|---|---|---|
| `rowcache.rs:8` | a height estimate is the old-width height, not rescaled | the anchor visibly jumps on a width change |
| `savedlist.rs:21` | other scripts are only lower-cased | someone needs another script's case rules |
| `settings.rs:236` | a short list of 12-hour locales from the environment | the OS setting matters |
| `worker.rs:165` | the newer ping is dropped, not the older | pings stop being resent (typing, presence) |
| `rowmenu.rs:141` | a timer, not "the first list after the write" | the list is re-read after sign-in |
| `recent.rs:6` | preference category and name follow the web app as remembered | the web app changes them |
| `api.rs:449` | steps run on the one worker thread | mtl-st1q (own thread for Login/Resume) |
| `api.rs:1373` | DNS lookup itself is not time-bounded | a stuck lookup blocks something more than its thread |
| `video-helper/src/main.rs:46` | the `unsafe` block is there because `ffmpeg-next` cannot pass probe options | ffmpeg-next adds the option |

## What is healthy

- **Per-frame structure improved where work was done:** `rowcache.rs`, the culled sidebar and thread rows, and `Anchor` exist and are tested; first-audit F3 (thread
  spawns) and F8 (`PostView` twice) are fixed; `spawn_media_thread` is split per key (no `unreachable!` left in the media path).
- **The dialog design system is complete:** no `egui::Window::new` outside `dialog.rs`; 17 modules use the one frame and the small kit. That is the cleanest
  piece of duplication removal since the first audit, with a spec under `docs/design`.
- **Dead code:** zero warnings from clippy `dead_code` across the whole workspace (and the only suppressed file, finding 10, is explained).
- **Tests:** 584 tests in 14 s; the 6 ignored ones are real benches or need the network/ffmpeg files, each with a reason; the pure logic of the newest
  features (priority 12 tests, boot 14, motion 11, rowmenu 13, dialog 11) is tested next to the code. Only `proto.rs` (types), `composer.rs` (egui drawing) and `picker.rs`
  (egui drawing) have none, which is reasonable.
- **No `unsafe` in `src/`; no vulnerabilities in 641 locked crates; licences and sources pass `cargo deny`.**
- **Build speed is fine:** 37 s check, 42 s clean release, 48 s test with compile, on a 12-core machine.
- **No `TODO`/`FIXME` in the tree** and no `thread::spawn` sprawl any more (24 sites, 7 in `video.rs` for the player).
- **Vendored crate** is small (3,086 lines, one patch, licences kept, documented in `Cargo.toml`): cost is only watching upstream.

## Update: main_ui and drain split (mtl-zmt.8, .9, .10 in part)

`main.rs` is now 3,406 lines (was 5,424). `main_ui` is 29 lines (clippy: 1,310 lines, cognitive complexity 128 before) and calls one method per
panel (`src/ui_*.rs`, longest 164 lines: the message list, `center_panel`); what flows between panels is one `FrameActs`. `drain` is 88 lines
(clippy: 642 lines, complexity 108 before) over handlers in `src/drain_*.rs` (longest about 50 lines). No function in the new files has a
cognitive complexity above 25. `SendState` and `BurnState` group 7 of the `App` fields; the media caches, composer and search groups are
still to do (mtl-zmt.10 stays open). The mtl-3pp.3 question is answered by a test: the gate and the worker's gated channel already drop a
late answer of an ended session, so no fix was needed. Proof of identity: every demo scene (51, dark and light) renders byte-identical before
and after each commit (rendered back to back with the old binary, because the pictures depend on the wall clock; `splash` is animated and
not compared), the four `perf_*` benchmarks are within noise, 636 tests (2 new) and clippy are clean.

## Next concrete refactor steps (epic mtl-zmt)

Done: .1 posts, .2 proto, .3 worker, .4 post_view, .5 widgets. `main.rs` is 5,034 lines (4,572 without tests). Left, in this order:

1. **mtl-zmt.9 `main_ui`** (1,192 lines): first pure moves, no state change: `windows()` (the list of every open dialog and window, probably 250+ lines) and `login_screen`/`splash`
   already separate; then `sidebar_panel`, `header_bar`, `thread_pane`, `composer_panel`, `message_pane`. Run `perfbench` after each.
2. **mtl-zmt.8 `drain`** (628 lines): one `drain_*` per family; add the `sign generation` guard test (mtl-3pp.3) in the first extracted family.
3. **mtl-zmt.10 `App` field groups**: `SendState` (7 fields), `BurnState`, then media caches, composer, search. Goal: below 100 fields and fewer than 15 top-level `use super::*`.
4. **mtl-zmt.6 / .7** (viewer, YouTube, delete confirm, `search_ui`, `switcher_ui`): about 450 lines, quick wins, any time.
5. **New: worker `handle` families** (finding 5) and the dm/channels/details window functions (finding 4).
6. Small: text helper merge (7), send path merge (8), `confirm.rs` allow (10), eprintln (13).

Target after steps 1-3: `main.rs` about 2,500 lines, no function in it over 150 lines, `App` under 100 fields.

## Prioritized plan

| Order | Item | Bead | Size |
|---|---|---|---|
| 1 | Split `main_ui` into panels | mtl-zmt.9 (P1) | 1 to 2 sessions |
| 2 | Split `drain` by family, add the stale-answer test | mtl-zmt.8 (P1), mtl-3pp.3 | 1 to 2 sessions |
| 3 | Release profile, CI, `deny.toml`, audit gate | mtl-a6b (P2) | 0.5 session |
| 4 | Group `App` fields | mtl-zmt.10 (P2) | 2 sessions |
| 5 | Merge six text helpers | new | 0.3 session |
| 6 | One send path | new | 0.3 session |
| 7 | Split worker `handle` by family | new | 0.5 session |
| 8 | Window function splits (extend mtl-9fw) | mtl-9fw | 1 session |
| 9 | Small: confirm allow, eprintln, demo feature gate, chrono plan | new | 0.5 session |

## Verdict

Healthy where data is untrusted and where it was cleaned up (dialogs, pool, post view); the debt is that `main_ui` (1,192 lines, cc 127) and `drain` (628, cc 106)
are bigger than a day ago. Fix first: mtl-zmt.9 and mtl-zmt.8, then the release/CI gate.

Lean: about -60 lines (text helpers -25, send path -25, confirm/eprintln -10), and up to 593 lines of demo code out of the release binary; the real gain is
structure. -0 dependencies now; -1 (`chrono`) later.

Not checked: the text of `categories.rs`, `api.rs`, `settings.rs`, `custom_status.rs`, `player.rs`, `youtube.rs` beyond their function lengths; whether the `tools/*.sh`
scripts changed; Linux and Windows code paths; runtime frame time and `refresh_known` cost (the performance audit owns measurement); the test bodies were sampled, not read in full
(no test found that only re-implements the code it checks, in the sample of about 40).

## Beads

New (label `audit`): mtl-8uld (worker `handle` split, P3), mtl-8hsn (text helper merge, P3), mtl-x8li (one send path, P3), mtl-su11 (confirm allow, demo gate, eprintln, P4),
mtl-zssf (chrono plan and `deny.toml`, P4). Extended: mtl-zmt.8, .9, .10, mtl-9fw, mtl-a6b, mtl-zks, mtl-51a.
