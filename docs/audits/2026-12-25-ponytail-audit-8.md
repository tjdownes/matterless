# Ponytail audit 8, 2026-12-25

Read-only audit of `next` at `28b7fc0`, focused on what merged since audit 7 (`23a50eb`, PRs #102 to #115): live connections to other servers, formulas and PDF pages in helper programs, sound files, custom colours, OAuth apps, plugins and team schemes in the Admin console, username change, deletes missed while offline, the screen-reader list, the local test server, packaging. Special attention to damage from merges resolved by hand. Findings come from reading code and documents; `tools/check.sh` was run and passes (1,277 app tests in 21 s, 50 ignored). Paths are relative to the repository root.

What this repo does: matterless is a native desktop client for Mattermost chat servers, one person per running app. Load assumed: one user, a few servers, a large account (hundreds of channels, thousands of posts) and a server that may send hostile data.

## Should fix

**1. The README and help contradict themselves, for the fourth audit in a row** (mtl-uc4p, bug)
- **What:** merges kept both versions of a line:
  - `README.md:108`, `:111`, `:112`: three Admin console bullets, each missing something. Two call Permissions read-only; it can be edited.
  - `README.md:113` says several servers, a tray icon and start at login are not supported; `:115` says there are no live notifications from other servers. All four are built, as `:104` and `:109` say. `:114` is the old text of `:109`.
  - `README.md:233` (old `servers.rs` row), `:240` (old player row), `:244` (old `src/admin/` row) and `:312` (old roadmap line) repeat a newer line.
  - `docs/help.md:145`, `:151`, `:152`: three "Remove" bullets. `:154` says the other servers are checked once a minute without notifications; `:146-147` say the opposite, which is right. `:585` is the old text of `:587`.
  - `docs/help.md:702-703`: two "Not supported yet" paragraphs, both listing something that is built.
  - `src/pdf.rs:4-8`: a sentence was inserted in the middle of another thought.
- **Problem:** a reader is told that finished features do not exist.
- **Fix:** the bead names the line to keep in each case. Then add a few lines to `tools/check.sh` that fail when README or help has two list items with the same first 40 characters, or two rows with the same first cell in one table. Tried here: it finds 9 of these pairs and one false alarm (the README's two platform tables, so compare within a table).
- **If skipped:** it comes back with the next batch. Asking people to reread (audit 7) did not work.

**2. The keychain can still freeze the window** (mtl-08rl, bug; `src/drain_session.rs:18`, `:96`, `src/servers.rs:233`, `src/main.rs:1337`)
- **What:** removing a server now uses the keychain on a thread (mtl-ydll). Signing in, signing out, an expired session and replacing the only server still use it on the thread that draws the window.
- **Problem:** while macOS asks for permission, the window does not react. From reading code only.
- **Fix:** one keychain thread that takes jobs in order and sends errors back as an event. Order matters: a delete and a later save for the same server must not swap.
- **If skipped:** rare on a signed build; likely after every rebuild of an unsigned one.

**3. Parity matrices: duplicate totals and rows** (mtl-ui9p; see the table below)
- **What:** `specs/073-client-parity/parity-matrix.md` has three totals (`:302`, `:303`, `:306`), none of them right. `specs/060-admin-console/parity-matrix.md` has two rows twice with different statuses.
- **Problem:** the plan is steered by these numbers.
- **Fix:** the rows listed below.
- **If skipped:** small errors; the matrices are far better than at audit 7.

**4. Documents disagree about what was tried on a server** (mtl-fiyt)
- **What:** `docs/help.md:620`, `:622`, `:624`, `:674`, `:678` say these Admin pages were never run against a real server. `docs/testing.md` lists passing tests against Mattermost 12.2.1 for them. Several open beads are out of date in the same way (list in the bead). `docs/decisions.md:11-12` still describes one signed-in server and a poll each minute, replaced by `:56`. The README numbers (`:154-163`) are from 2026-12-20 and say 25 MB; mtl-torq measured 28.4 MB.
- **Problem:** users are warned about risks that are gone, and finished checks get planned again.
- **Fix:** reword the five lines, mark the two decisions as replaced, rerun `tools/stats.sh`.
- **If skipped:** no harm to the program.

**5. `main.rs` keeps growing** (mtl-1wmw, mtl-zmt; no new bead)
- **What:** 3,399 lines without tests (3,357 at audit 7, budget 1,500). `api.rs` is second with 2,159 (2,096).
- **Fix:** the move already planned in mtl-1wmw.
- **If skipped:** about 40 lines more per batch, half of the earlier pace.

**6. Long functions** (mtl-kink, mtl-8uld, mtl-9fw; no new bead)

| Function | Now | Audit 7 |
|---|---|---|
| `worker.rs` `handle` | 809 | 799 |
| `channels.rs` `chans_ui` | 301 | 301 |
| `details.rs` `details_ui` | 296 | 296 |
| `main.rs` `with_config` | 243 | 240 |
| `post_view.rs` `draw_post` | 229 | 231 |
| `security.rs` `page` | 198 | 182 |
| `admin/screen.rs` `admin_page` | 137 | 120 |
| `admin/list.rs` `table` | 119 | 119 |
| `admin/schemes.rs` `view` | 109 | 104 |

## Nice to have

**7. Test helpers are written again and again** (mtl-q96r). Three small HTTP servers for tests do nearly the same (`src/admin/crud.rs:308`, `src/admin/schemes_team.rs:316`, `src/api.rs:2721`), and 39 files build a demo app by hand. Merge the two Admin servers first; move the rest when a file is touched.

**8. Small duplicates and limits** (mtl-ghgr). Presence colour and words twice (`src/profile.rs:130`, `src/ui_sidebar.rs:160`); the list of formulas that failed has no size limit (`src/latex.rs:221`); the PDF helper's memory cap ignores the cost of each block (`pdf-helper/src/main.rs:32`), which the formula helper counts. The app's own memory watch is the second line there. mtl-8hsn and mtl-sppe are the same task.

## Delete list

| Delete | Where | Lines |
|---|---|---|
| Old copies of bullets and rows | `README.md:113-115`, two of `:108`/`:111`/`:112`, `:233`, `:240`, `:244`, `:312` | 9 |
| Old copies of bullets | `docs/help.md:145`, `:151`, `:154`, `:585`, one of `:702`/`:703` | 5 |
| Wrong totals and duplicate rows | `specs/073-*/parity-matrix.md`, two totals and one "Overall"; `specs/060-*/parity-matrix.md:198`, `:201` | 5 |
| Second Admin test server | `src/admin/schemes_team.rs:316` | about 30 |
| Second presence table | `src/ui_sidebar.rs:160` | 5 |

Looked at and kept:

- **PDF supervision (mtl-un0m): close it.** `src/pdf.rs` has no supervision of its own. It uses `video::run_once`, shared with video posters: one process per file, in the macOS sandbox, with a memory watch and cancel. `src/helper.rs` keeps one process alive for many requests. One supervisor for both needs four options and removes almost nothing.
- **`video::beside` and `helper::beside_app`:** the first calls the second and adds what the sandbox needs. Not a duplicate.
- **LaTeX in the app:** nothing of the old drawing code is left, and the formula crates are only in `latex-helper`.
- **Dependencies:** every dependency of the app is used. Checked by searching, not with `cargo machete` (mtl-6gg4 would automate it).
- **Settings:** every field in `Settings` is read somewhere. The Bot Accounts settings page that is never drawn is known (mtl-b37.40).
- **`shortcut:` comments:** all read; none is out of date.
- **Test server tests:** 20 on `next`, with shared sign-in, channel and undo helpers and no fixed waits. The other 18 of the 38 are on the unmerged branch `feat/server-tests-3`. They were only skimmed: one test there waits up to 200 s, which is most of a run of 3 to 4 minutes and is stated in its docs.
- **Packaging scripts:** the four programs are listed the same way in the macOS, Linux and Windows scripts, the signing and the licence notices.

## Parity matrices against the code

Score = (have + half of partial) / rows in scope. "Built, unverified" counts as have, as the matrices do.

| Matrix | Written summary | Rows as written | Corrected | Have / partial / missing |
|---|---|---|---|---|
| 073 client | 94% (three totals) | 94.4% | **94.4%** | 162 / 14 / 3 |
| 069 left panel | none | 96.7% | **97.2%** | 85 / 5 / 0 |
| 060 admin console, whole file | none | 87.0% | **88.0%** | 100 / 20 / 5 |
| 060 section 1 (not admin) | none | 94.4% | **94.4%** | 55 / 7 / 0 |
| 060 without section 1 | none | 80.0% | **81.7%** | 45 / 13 / 5 |

Rows to change (line numbers in each `parity-matrix.md`):

- **073:** no status changes. Replace `:302`, `:303`, `:306` and both "Overall" lines by one total: 162 have, 14 partial, 3 missing, 12 out, 179 in scope.
- **069, to have:** 118 (member count, pinned and files buttons are in the channel header; calls are out).
- **060:** delete 198 (keep 200) and 201 (keep 199). To have: 124 (channel moderation can be edited and is tested against a server). Still partial, text to correct: 107 (the export exists, see 99).

Still missing: following the system's reduced motion and text size, the theme set in the account, `/messages/@user` links (073); Workspace Optimization, the audit log view, permanent user delete, editing a user's settings, the System Roles page (060).

## CLAUDE.md

The architecture line (other servers' connections) and the colour convention are already right at this commit. Two gaps, in mtl-fiyt: the architecture line does not name the helper programs (`video-helper`, `matterless-pdf`, `matterless-latex`, `matterless-signin`), and the build section does not say that `cargo run` alone does not build them.

## Fixed since audit 7

The tray after switching server, the hidden failed sign-out, removing a server off the UI thread; 42 wrong matrix rows; the single heading of `docs/decisions.md`; the `autostart.rs` row in the README. LaTeX, OAuth apps and plugin management are built. Still open: mtl-pwkv, mtl-2kl5, mtl-1wmw, mtl-08yk.

**Verdict:** the code is healthy; no wrong behaviour was found in what merged since audit 7 except the remaining keychain calls (2). The documents are the weak spot: fix 1 together with the check.

**Lean:** about -55 lines, -0 dependencies possible.

**Not checked:** no real server, Windows or Linux was used, the test server tests were not run, and nothing was measured. Matrix rows were checked by searching the code, not by using each feature; rows already marked `have` were not rechecked. Code unchanged since audit 7 was not reread. Security and performance have their own audits.
