# Ponytail audit 7, 2026-12-24

Read-only audit of `next` at `23a50eb`, focused on what merged since audit 6 (`4030ed7`, PRs #87 to #101): small client fixes, accessibility, spell check, several servers, tray icon and start at login, sync fixes, admin maintenance actions, permission editing, the local test server. Findings come from reading code, except finding 1, which a throwaway unit test confirmed (not committed). Nothing else was run or measured. Paths are relative to the repository root.

What this repo does: matterless is a native desktop client for Mattermost chat servers, one person per running app. Load assumed: one user, a few servers, a large account (hundreds of channels, thousands of posts) and a server that may send hostile data.

## Should fix

**1. After switching server, the tray, the Dock and Quit stop working** (mtl-gchi, bug; `src/servers.rs:244-254`, `src/tray.rs:104`)
- **What:** `switch_server` builds a new app state and copies the update check, badge and quit hook, but not the tray. The tray menu, the Dock click and a second launch keep signalling the old state, which nobody reads any more.
- **Problem:** with "close to tray" on, Open does nothing, Quit only hides the window, and a hidden window cannot be brought back without killing the app. The test showed both signals ("show" and "quit") getting lost.
- **Fix:** `next.tray = take(&mut self.tray);`, one assert in the switch test, and the tray added to "Carried over on purpose" in `specs/077-*/spec.md:12`.
- **If skipped:** anyone who uses both new features gets stuck. Both are off or unused by default, hence P2.

**2. The README and help contradict themselves again** (mtl-1trw, bug)
- **What:** merges kept both versions, as in audit 6:
  - `README.md:106` and `:108` are two copies of the Admin console bullet.
  - `README.md:107` says several servers, a tray icon and start at login are not supported; `:109-110` say they are.
  - `README.md:233-234` are two `src/admin/` rows; the table has no `autostart.rs`.
  - `README.md:106,108` call the Permissions pages read-only; they can be edited now.
  - `docs/help.md:661` lists channel roles and converting group messages as unsupported; both are built.
  - `docs/decisions.md` has six top-level headings instead of one.
  - `specs/040-last-channel/spec.md` says the settings file holds one server.
- **Problem:** a reader is told that finished features do not exist, and that a page that changes permissions cannot.
- **Fix:** delete `README.md:107`, one of `:106`/`:108` and one of `:233`/`:234` (keep the clauses of both), then correct the rest.
- **If skipped:** this is the second audit in a row with merge duplicates; whoever resolves a README conflict should reread the paragraph.

**3. The parity matrices understate what is built** (mtl-r99p; see the table below)
- **What:** 42 rows are wrong; most still say `missing` or `partial` for features that merged.
- **Problem:** the plan is steered by these numbers, and spec 073's own summary gives two different totals (`parity-matrix.md:301` and `:303`).
- **Fix:** correct the listed cells and recount. Update the row in the same commit as the feature.
- **If skipped:** finished work gets planned again.

**4. Switching server hides a failed sign-out** (mtl-p8lj, bug; `src/servers.rs:238`)
- **What:** if you did not choose to stay signed in, switching asks the old server to end the session, then drops the channel its answer comes back on.
- **Problem:** the new "sign-out failed" warning is never shown, so a session you think is closed may still be valid. From reading code only.
- **Fix:** send the failure to the new state, or say in the help that this sign-out is best effort.
- **If skipped:** rare (needs a network failure at that moment), but it concerns a live session. In the same file, `remove_server` (`:265`) reads the keychain on the UI thread, which can freeze the window while macOS asks for permission.

**5. `main.rs` keeps growing** (mtl-1wmw, mtl-zmt; no new bead)
- **What:** 3357 lines without tests (3280 at audit 6, budget 1500). `api.rs` is second with 2096.
- **Problem:** `with_config` is now 240 lines, mostly a field list; finding 1 is a field that such a list made easy to miss.
- **Fix:** the move already planned in mtl-1wmw. Do not add a "carry over" abstraction.
- **If skipped:** each feature adds about 80 lines.

**6. Long functions** (mtl-kink, mtl-8uld, mtl-9fw; no new bead)

| Function | Now | Audit 6 |
|---|---|---|
| `worker.rs` `handle` | 799 | 796 |
| `channels.rs` `chans_ui` | 301 | 301 |
| `details.rs` `details_ui` | 296 | 296 |
| `main.rs` `with_config` | 240 | not listed |
| `post_view.rs` `draw_post` | 231 | 228 |
| `security.rs` `page` | 182 | 178 |
| `admin/screen.rs` `admin_page` | 120 | 119 |
| `admin/list.rs` `table` | 119 | 119 |
| `admin/schemes.rs` `view` | 104 | new |

## Nice to have

**7. Two limits for one answer** (mtl-wk6e; `admin/schemes.rs:22`, `admin/schemes_edit.rs:17`). The viewer stops at 1000 permissions, the editor accepts 2000. Share one constant.

**8. "No -> Yes" is worded twice** (mtl-wk6e; `admin/schemes.rs:477`, `admin/schemes_edit.rs:180`). One small helper.

**9. Doc comments on the wrong function** (mtl-1trw; `src/scheduled.rs:288`, `src/rowmenu.rs:471`). New functions were inserted between a comment and the function it describes.

**10. "Is this channel on screen?"** (mtl-08yk, open since audit 6). `chat_hidden()` now also covers a window hidden to the tray, so forgetting it marks more unseen messages as read. Worth doing next.

## Delete list

| Delete | Where | Lines |
|---|---|---|
| Stale "not supported" bullet and the second Admin console bullet | `README.md:107`, `:108` | 2 |
| Second `src/admin/` row | `README.md:233` or `:234` | 1 |
| Extra headings | `docs/decisions.md:17,29,34,41,47` | about 10 |
| Second `PERMS_MAX`, second "No -> Yes" formatter | `src/admin/schemes_edit.rs` | about 3 |
| Video and GIF retry arms that never run (already mtl-2k8h) | `src/drain_media.rs` | see bead |

Looked at and kept: `autostart::write` resembles `store::write_private`, but that one tightens the parent folder's permissions, which must not happen to the system's autostart folders. No stale `shortcut:` comment was found.

## Parity matrices against the code

Score = (have + half of partial) / rows in scope. "Built, unverified" counts as have, as the matrices do.

| Matrix | Written summary | Rows as written | Corrected | Have / partial / missing |
|---|---|---|---|---|
| 073 client | 88% | 90.4% | **93.8%** | 159 / 16 / 3 |
| 069 left panel | none | 89.3% | **96.7%** | 84 / 6 / 0 |
| 060 admin console, whole file | none | 72.4% | **85.6%** | 96 / 22 / 7 |
| 060 section 1 (not admin) | none | 67.7% | **92.7%** | 54 / 7 / 1 |
| 060 without section 1 | none | 77.0% | **78.6%** | 42 / 15 / 6 |

Rows to change (line numbers in each `parity-matrix.md`):

- **073, to have:** 34 paste copied files, 81 custom emoji in text, 178 password, 179 multi-factor, 180 sessions, 181 access tokens, 277 sidebar cost. **To partial:** 177 (email is built, username is not).
- **069, to have:** 82 and 143 add to a channel, 97 mark as unread, 112 channel settings, 114 members, 124 direct message window, 126 new category, 131 create a team, 144 profile fields. **To partial:** 38 (invite is in the "+" menu, not a row), 129 (no adding by name, mtl-yab0.10), 130 (no team icon, mtl-yab0.12).
- **060, to have:** 20 threads, 22 file search (unverified, mtl-tmu), 30 own status, 43 recent mentions, 46 reminders, 47 forward, 48 priority, 52 archived channels, 55 to 57 convert and rename, 59 channel roles, 63 to 65 teams, 72 shortcuts, 75 link previews, 76 bot cards, 199 bot settings. **To partial:** 61 invite, 62 team settings, 122 team detail.

Still missing: OS reduced motion, LaTeX and `/messages/@user` links (073); OAuth apps, plugin management, Workspace Optimization, audit log view, permanent user delete, editing a user's settings, the System Roles page (060).

## Fixed since audit 6

README duplicates of audit 6 (new ones came in, finding 2); the "not built yet" texts and spec 007; the finished beads; `parse_following` removed; quitting asks about unsaved admin input; a time limit on the WebSocket's DNS lookup. Still open: mtl-pwkv, mtl-2kl5, mtl-1wmw, mtl-08yk.

**Verdict:** healthy code with one real bug from two features merged side by side. Fix 1, then the documents (2, 3).

**Lean:** about -16 lines, -0 dependencies possible.

**Not checked:** clippy, the full test suite and benchmarks were not run for this audit; no real server, Windows or Linux was used. No test covers the keychain part of removing a server, the unread check for other servers (`ask_loop`, noted in mtl-l5zh) or start at login on Windows. Matrix rows were checked against code and closed beads, not by using each feature; rows already marked `have` were not rechecked. Code unchanged since audit 6 was not reread. Security and performance have their own audits.
