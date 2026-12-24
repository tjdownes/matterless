# Ponytail audit 6, 2026-12-24

Read-only audit of `next` at `4030ed7`, focused on what merged since audit 5 (`548ef2d`): the Admin console as a screen, single sign-on, syntax colours and message images, reply-thread follow-ups, draft sync, the audit 5 fixes. Nothing was built, run or measured; findings come from reading code. Paths are relative to the repository root.

What this repo does: matterless is a native desktop client for Mattermost chat servers, one person per running app. Load assumed: one user, a large account (hundreds of channels, thousands of posts) and a server that may send hostile data.

## Should fix

**1. The README says two things twice** (mtl-1hp4; `README.md:164-165`, `:228-229`)
- **What:** a merge kept both versions of two entries: the "No telemetry" bullet and the `src/admin/` table row.
- **Problem:** the two bullets disagree: one names single sign-on, the other says images in messages wait for a click. The old row still calls the console a window.
- **Fix:** keep one of each, with both clauses. 2 lines go.
- **If skipped:** readers get a different privacy statement depending on which bullet they read.

**2. Text that is no longer true** (mtl-s4md)
- **What:** the Settings switch says the admin pages "are not built yet" (`src/settings.rs:851`, repeated in `docs/help.md:535`); spec 007 lists syntax highlighting and mention styling as out of scope (`specs/007-markdown/spec.md:31`).
- **Problem:** most admin pages are built and change the server; both spec items now exist.
- **Fix:** reword to "preview"; update the spec line.
- **If skipped:** an admin thinks the pages are inert.

**3. Four beads are fixed but open** (mtl-govl P2, mtl-p223 P2, mtl-ai7z, mtl-br8u)
- **What:** each says "close when merged"; PR #80 merged them.
- **Problem:** the open list overstates the bugs.
- **Fix:** close them. Audit 5's mtl-ff4v.8 is for its owner to check.
- **If skipped:** someone redoes finished work.

**4. The sign-in answer is checked by two copies of one rule** (mtl-2kl5; `src/sso.rs:89`, `signin-helper/src/lib.rs:31`)
- **What:** the Linux sign-in window and the app each check the server, subpath and token of the returning link.
- **Problem:** they work the subpath out differently, and no test feeds one's output to the other. If one changes, the window closes and the app refuses a good sign-in.
- **Fix:** one round-trip test (`Attempt::page` to `nav` to `accept`, server under a subpath), with the helper library as a dev-dependency.
- **If skipped:** drift shows up only on a real server (mtl-o20z, not yet run).

**5. Login and sign-on UI grew inside `main.rs`** (mtl-1wmw)
- **What:** `login_screen`, `sso_ui` and `poll_sso_window` sit in the already oversized file.
- **Problem:** about 3280 lines without tests (budget 1500, 3100 at audit 5). Nothing tests what happens when the sign-in window closes or fails.
- **Fix:** move them, with `on_sso_*`, to `ui_login.rs`; one test for `poll_sso_window`. No new types.
- **If skipped:** the file keeps growing with each sign-in feature.

**6. "Is this channel on screen?" is written out again and again** (mtl-08yk)
- **What:** the Admin screen added `!chat_hidden() && current == channel` to notify, read and announce paths (`main.rs:2388,2623,2672,2683`, `notifprefs.rs:93`, `unread.rs:196`, `ui_frame.rs:278`).
- **Problem:** the next such path can forget half of it and mark unseen messages read.
- **Fix:** one `App::on_screen(channel)`.
- **If skipped:** the same kind of drift as the old window lists.

**7. Long functions** (mtl-kink, mtl-8uld, mtl-9fw; no new bead)

| Function | Now | Audit 5 |
|---|---|---|
| `worker.rs` `handle` | 796 | 786 |
| `channels.rs` `chans_ui` | 301 | 300 |
| `details.rs` `details_ui` | 296 | 296 |
| `post_view.rs` `draw_post` | 228 | 228 |
| `security.rs` `page` | 178 | 178 |
| `admin/screen.rs` `admin_page` | 119 | new |
| `admin/list.rs` `table` | 119 | new |

Split `handle` by command family first. `table` has a natural cut: its row drawing and keys.

## Nice to have

All in mtl-pwkv.

**8. Undo-history clearing is copied four times** (`kit.rs:149`, `widgets.rs:103`, `admin/actions.rs:464`, `interact.rs:590`). One `kit::forget_undo(ctx, id)`, so a fifth password box has one call to make.

**9. `crt_apply` does its costly check first** (`threads.rs:302`). `any_modal()` runs every frame although a change is almost never waiting. Return early when `crt_owed` is empty.

**10. `hashed` in `admin/list.rs:413`** builds a hasher factory to hash one string; a plain `DefaultHasher` reads better.

## Fixed since audit 5

Window lists are one list (`windows_over_lists`); `security` uses `may_have_happened` and hooks no longer have their own rule; a newer release cancels the older download; password fields clear their undo history in `kit::Field` itself (`secret_field` deleted); README lists `security`, `recall`, `wsproxy`.

**Verdict:** healthy code; fix the README (1) and close the finished beads (3), then the sign-on test (4).

**Lean:** about -30 lines, -0 dependencies possible.

**Not checked:** no tests, clippy or benchmarks. Only skimmed: `perfbench.rs`, `vendor/`, `tools/third-party-notices.sh`, `THIRD-PARTY-NOTICES.md`, the tests in `markdown.rs`/`embeds.rs`/`notifprefs.rs` changes, smaller one-line changes (`bookmarks`, `cards`, `priority`, `rowmenu`, `proto`). Code not changed since audit 5 was not re-read. Security and performance of the new code belong to their own audits.
