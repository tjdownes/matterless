# Ponytail whole-repo audit, 2026-12-20

Branch `chore/audit-2026-12-20`, cut from `next` at 8320f47. Report only: no source file was changed.

**What this repo does:** matterless is a native desktop client for Mattermost (Rust, egui). The UI runs on the main thread, one worker thread
makes REST calls, one thread holds the WebSocket, and they talk over channels. Two small helper crates exist: `video-helper` (FFmpeg) and `url-handler` (macOS URL-event glue); they are the only places with `unsafe`.
**Load assumed:** one person on one desktop, but a big server: many channels, thousands of users in the name map, busy channels, GIFs and videos,
and a server that can be slow, down, or hostile (it sends the data this app parses). Many such clients may hit one server.

## How it was measured (all in a scratch folder, nothing committed)

- `cargo clippy -p matterless --all-targets -W clippy::cognitive_complexity -W clippy::too_many_lines -W clippy::too_many_arguments -W clippy::type_complexity -W dead_code -W clippy::large_enum_variant`
  (12 s). Result: 13 `too_many_lines`, 3 `cognitive_complexity`, **zero** dead-code warnings, zero other warnings.
- A short script that finds the longest `fn` in every crate (the lengths below).
- `cargo test -p matterless`: 411 passed, 3 ignored, 14 s run, 32 s with compile.
- `cargo tree -d` for duplicate crates. `tools/third-party-notices.sh` has no check mode (it regenerates the files); it was run, and `git status` stayed
  clean afterwards, so the licence files are unchanged. 0 missing licence texts, 193 distinct texts.
- Not run: a release build (long; the release binary found in the main checkout is 25.7 MB, a debug one 117 MB).

## Metrics

| Item | Value |
|---|---|
| Rust lines, all crates | 27,365 (app `src/` 26,521, video-helper 764, url-handler 80) |
| `src/main.rs` | 6,478 lines (24% of everything); tests start at line 6,024 |
| Next largest | api.rs 1,656; categories.rs 1,373; files.rs 907; player.rs 891; markdown.rs 853; settings.rs 851 |
| `App` struct (`main.rs:2451-2680`) | about 230 fields in one struct |
| Modules that `use super::*` (reach private `App` fields) | 40 of 44 |
| Thread spawn sites | 74 (61 in main.rs) |
| Unit tests | 411 passing; `main.rs` has 30 of them in 6,478 lines |
| Cargo.lock entries / distinct crates in the normal tree | 641 / 356 |
| `unsafe` | only in `url-handler/src/lib.rs` and `video-helper/src` (as the project rules say); none in `src/` |
| Dead code allowances | 6, each with a reason comment |

Longest functions (lines, clippy limit is 100):

| Lines | Function | Where | Cognitive complexity |
|---|---|---|---|
| 991 | `App::main_ui` | main.rs:4961 | 103 (limit 25) |
| 584 | `App::drain` | main.rs:4220 | 105 |
| 517 | `handle` | main.rs:700 | under limit, but 61 `thread::spawn` inside |
| 238 | `details_ui` | details.rs:366 | |
| 223 | `chans_ui` | channels.rs:381 | |
| 183 | `App::new` | main.rs:2802 | |
| 157 | `show_picker` | picker.rs:29 | |
| 154 | `draw_post` | main.rs:1894 | |
| 144 | `search_ui` | main.rs:3817 | |
| 105 | `sign_out_keeping` | main.rs:3001 | |
| 104 | `spawn_media_thread` | main.rs:492 | |
| (35) | `api.rs:1431` | | 35, the only one outside main.rs over the limit |

## Findings

I found no confirmed wrong-result bug and no exploitable hole in the paths I read. The ranking below is therefore by cost to the project's tenets.

### Must fix

None. (See "What is healthy" for what was checked.)

### Should fix

1. **`main_ui` and `drain` are two giant functions** (`src/main.rs:4961-5951`, `src/main.rs:4220-4803`)
   - **What this is:** `main_ui` draws the whole window every frame (sidebar, header, message list, composer, every dialog). `drain` reads every
     answer that background threads send back and changes the app state for it.
   - **Problem:** 991 and 584 lines, complexity 103 and 105 against a limit of 25. Nobody can hold this in their head, and a change to one dialog
     risks the rest. `drain` has no direct test: the logic that is tested was pulled out into small helpers, but the big `match` on `Evt` was not.
   - **Fix:** Split by job, not by line count. `main_ui` into one method per panel (sidebar, header, list, composer) and one for "which modal is open".
     `drain` into one method per event family (posts, channels, media, profile, admin), each a plain `match` arm group. Move state changes that need
     no UI into pure functions with a test, as `merge_posts` already is.
   - **If we skip it:** Every feature keeps adding lines to these two. Review gets slower, and a missed `return` or borrow inside one arm is easy
     to write and hard to see.

2. **`main.rs` is a 6,478-line god file with a 230-field `App`** (`src/main.rs:2451-2680`; 40 of 44 modules start with `use super::*`)
   - **What this is:** The crate root holds the protocol enums, the worker, the media threads, post drawing, the sidebar, the search window, the
     YouTube and video windows, and the unit tests. Child modules reach into private `App` fields, so there is no real boundary.
   - **Problem:** Anything can touch any state, so no part can be understood or tested alone. This is the biggest threat to "concise and easy to
     maintain".
   - **Fix:** The refactor epic (see Beads). Order: pure helpers first, then protocol and worker, then drawing, then windows, then splitting `drain`,
     `main_ui`, then grouping `App` fields into small structs (media caches, composer, search). One extraction per session.
   - **If we skip it:** Merge conflicts between parallel branches in one file, slower compiles of the single crate unit, and more regressions.

3. **The worker runs REST calls one at a time and also spawns a thread per command, without limit** (`src/main.rs:700-1250`, 61 spawn sites)
   - **What this is:** `handle` answers each `Cmd`. Some run on the single worker thread (edit, react, delete, channels, read marks). Others
     start a new OS thread for every request (profile, favorites, presence, unread, and so on).
   - **Problem:** Two opposite faults. (a) A slow call on the worker (timeouts are up to 30 s, downloads 120-600 s on their own threads) holds every
     other worker command and sign-out behind it. (b) The spawned ones have no cap: a burst (opening many profiles, a long channel list) means
     that many threads and that many parallel requests to the same server.
   - **Fix:** Keep the worker for quick calls but give the slow ones a small fixed pool (the direct-picture pool at `main.rs:450` is the pattern: 3
     threads reading a shared queue). Replace the 40-odd one-line `thread::spawn(... out.send(...))` arms with one helper `bg(c, out, |c| ...)` so
     the pool is one place.
   - **If we skip it:** One slow server makes the whole app feel frozen; a request burst can trip a server's rate limit.

4. **No handling of rate limits, and a fixed reconnect delay** (`src/api.rs`, no `429` or `Retry-After` anywhere; `src/api.rs:1162`)
   - **What this is:** Mattermost Cloud and many hardened servers answer `429 Too Many Requests` with a `Retry-After` header. The WebSocket loop
     waits a flat 3 s after any failure.
   - **Problem:** A `429` is shown as a plain error and the request is lost (or, for pictures, retried after 1 s, which makes it worse). When a
     server is down, every client reconnects every 3 s forever, and all clients drop and return at the same moment (a "thundering herd").
   - **Fix:** In `explain()`, map `429` to a typed error that carries the wait; the media thread honours it instead of its fixed 1 s sleep. In
     `ws_loop`, wait `3 s * 2^min(fails,5)` (about 90 s at most) plus a little random jitter. About 15 lines.
   - **If we skip it:** Bursts against a rate-limited server lose avatars and actions; an outage turns into a reconnect storm on recovery.

5. **Per-frame work that grows with server size** (`src/linkguard.rs:14-27`, `refresh_known`)
   - **What this is:** Every frame, before drawing, the app hashes every user name and every channel name with the default (slow, secure) hasher
     to see whether the name list changed.
   - **Problem:** With 5,000 names, that is 5,000 string hashes at 60 frames per second for nothing most frames. It also runs while the app is idle
     if anything asks for a repaint (typing, hover, the 100 ms player timer).
   - **Fix:** Bump a `names_gen` counter where `names` and `channels` are actually written (a few sites in `drain`, plus `lookup_dm_names`) and
     compare that one number. Deletes the hash closure.
   - **If we skip it:** Fine on a small server; steady CPU cost, and battery on a laptop, on a large one.

6. **The central state machine has no direct tests** (`handle`, `drain`, `main_ui`; `main.rs` has 30 tests in 6,478 lines)
   - **What this is:** The risky logic (stale answers after sign-out, "undo on failure", merge of live and fetched posts) is partly tested through
     helpers (`merge_posts`, `apply_reaction`, `gap_survivors`: good), but the glue that calls them is not.
   - **Problem:** Known open bug `mtl-3pp.3` (an old answer applying after sign-out and sign-in again) lives exactly in this untested glue.
   - **Fix:** While splitting `drain` (finding 1), make each family a function over a plain state struct so a test can feed an `Evt` and look at
     the result. Add the session-generation test first (it is already a bead).
   - **If we skip it:** The next refactor is done blind.

7. **A second tier of long functions** (`src/details.rs:366` 238 lines, `src/channels.rs:381` 223, `src/picker.rs:29` 157, `src/main.rs:1894` 154,
   `src/main.rs:3817` 144, `src/main.rs:2802` `App::new` 183, `src/main.rs:3001` 105, `src/main.rs:492` 104)
   - **What this is:** Window and dialog drawing functions that each build, lay out and handle clicks for a whole window.
   - **Problem:** Same as finding 1 at smaller scale. `spawn_media_thread` mixes four jobs (emoji, GIF, video poster, still pictures) in one loop,
     with `unreachable!()` arms for the keys already handled above (`main.rs:536-545`): the compiler is not helping there.
   - **Fix:** Split by job: one function per `Key` kind in the media thread, so the `unreachable!` arms disappear; split dialog functions into
     "draw list" and "draw footer/actions". Do not split any that are under 100 lines.
   - **If we skip it:** Slow creep; these are the next hotspots.

8. **The same big struct is built twice by hand** (`src/main.rs:5447` and `src/main.rs:5662`, `PostView { ... }` with about 30 fields)
   - **What this is:** The message list and the thread pane both create a `PostView`. The two lines are near copies; one differs only in `inline`,
     `me` and a 16-term `modal_open` expression (the second line).
   - **Problem:** A field added or changed in one and forgotten in the other makes the thread pane behave differently from the channel pane. The
     `modal_open` rule (which dialogs count as open) exists in the second place only and is already a different rule from the first (`sw_open`).
   - **Fix:** One `fn post_view(&self, inline: ...) -> PostView` and one `fn any_modal(&self) -> bool`. Removes roughly 15 long lines.
   - **If we skip it:** The two panes drift apart (hover, shortcuts blocked behind a dialog in one pane but not the other).

9. **No release profile, no CI, no automated vulnerability or licence-drift check** (`Cargo.toml` has no `[profile.release]`; no `.github/`)
   - **What this is:** Release builds use cargo defaults. The licence script only regenerates files. Nothing runs `cargo audit`/`cargo deny` or the tests
     on a schedule.
   - **Problem:** 356 crates are in the normal tree. A new advisory (a decoder bug in `image` or an HTTP bug in `ureq`) would not be noticed; the
     binary is larger than it needs to be (25.7 MB found).
   - **Fix:** Add `[profile.release] lto = "thin", codegen-units = 1, strip = true, panic = "unwind"` (keep unwind: the code relies on
     `catch_unwind` around image decoders at `main.rs:466` and `main.rs:518`). Add a one-file CI (`cargo test`, `clippy -D warnings`,
     `cargo audit`) and a `--check` mode to `tools/third-party-notices.sh` that fails on a diff.
   - **If we skip it:** A known-vulnerable dependency ships unnoticed. Measure the size and build time before and after; I did not.

10. **Duplicate dependency versions** (`cargo tree -d`)
    - **What this is:** Two copies of `objc2` (0.5 and 0.6) with their `block2`, `objc2-app-kit`, `objc2-foundation`, `core-foundation`;
      `bitflags` 1 and 2; `miniz_oxide`; `rustc-hash` 1 and 2; `syn` 2 and 3; `webpki-roots` 0.26 and 1.x.
    - **Problem:** Extra compile time and binary size. The `objc2` split comes from `rfd`/`notify-rust`/`cpal` versus the app's own 0.6 and from
      `wry`; `webpki-roots` 0.26 is pulled in by tungstenite's `rustls-tls-webpki-roots` feature that, by the comment in `Cargo.toml`, is only switched
      on for rustls support and the roots are never used.
    - **Fix:** Check whether tungstenite offers a rustls feature without a root store, and drop the dependency if so. For the rest, wait for the
      upstream bumps; do not fork. Re-run `cargo tree -d` after each `cargo update`.
    - **If we skip it:** A little more build time and a few hundred KB; a root-store crate is shipped that nothing uses.

### Nice to have

11. **Four `dead_code` allowances on `video_proto.rs`** (`src/video_proto.rs:40,52,92,103`) exist because the app and the helper share one file.
    That is a decision and is explained; consider moving the shared types to a tiny `video-proto` crate that both depend on, which also removes
    the "copy of the helper's parser" risk. Low priority.

12. **`api.rs:1431` is the one non-main.rs function over the complexity limit (35)**; it is the post-parsing path for server data, so worth a
    careful split only when it is next changed.

13. **Fixed-name debug prints** (`main.rs:4057,4073,6006`: `eprintln!("[matterless] external link ...")`) log link handling to stderr in release
    builds. They contain no address, so no leak, but they are noise; remove or gate on a debug env var.

Smaller issues left out: about 5 (naming in `main.rs` helper order, a few 150-column lines, `unwrap()`s that are all on lock or test paths in
the sample I read).

## What is healthy

- **Hostile server data is handled on purpose.** Every picture, GIF, emoji and avatar download has a byte limit (`api.rs:365-859`,
  `media.rs:111-115`), decoders have size and frame limits with a test that the memory total stays under `GIF_MAX_TOTAL`, and decoder panics are caught
  (`main.rs:466,518`). JSON bodies go through `ureq`'s built-in 10 MB cap. Names are cleaned of bidi and invisible characters, and ids are
  checked with `safe_id` before they go into a URL path.
- **Tokens and secrets.** The session token goes to the OS keychain; the token sent in `Authorization` is not forwarded across redirects (ureq's
  default). No secrets in the repo, no `println!` of tokens (the six `eprintln!`s carry no address or token).
- **Files and URLs.** Saved files get a safe name and a quarantine flag on macOS (`files.rs:168`); "open" only runs for allowed file kinds with
  no shell (`files.rs:262-273`); links that hide their destination ask first (`linkguard.rs`); every link passes one filter
  (`markdown::filter_open_url`).
- **`unsafe` is confined** to `url-handler` and `video-helper` as the rules require, each block with a comment; `av_max_alloc` is set in the helper.
- **Caches are bounded.** Pictures are evicted by last drawn frame (`main.rs:3152`), `prepared` and `guard` are bounded and cleared together, typing
  and drafts have removal paths, the rest are keyed by channel or post and cleared on sign-out. No unbounded growth found.
- **Direct image fetches are capped** to a 3-thread pool (`main.rs:450`): the model for fixing finding 3.
- **Tests and lints.** 411 tests pass; clippy with the strict set above shows no dead code and no warnings except length/complexity; every `shortcut:`
  is a named decision.
- **Licences unchanged**: the script's regeneration produced no diff; no missing licence texts.

## Verdict

Healthy where it handles untrusted data; the debt is structural. Fix first: the `main.rs` split (findings 1, 2, 6, 7, 8) done as the refactor epic,
then rate limit and reconnect back-off (4) and the worker/thread cap (3).

Lean: about -400 lines from findings 8, 5, 7 and the `thread::spawn` boilerplate in 3; the split itself moves code and adds none. -1 or -2
dependencies possible (finding 10).

Not checked: a release build (size and time), runtime profiling of the frame loop, the full text of `api.rs`, `categories.rs`, `settings.rs`,
`custom_status.rs`, `notify.rs` and `player.rs` (read only at the points listed), the macOS bundling script `tools/bundle-macos.sh`, and
any Linux or Windows code paths. Findings 5 and 9 are estimates from reading, not measurements.
