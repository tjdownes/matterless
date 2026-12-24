# Ponytail audit 5, 2026-12-24

Read-only audit of `next` at `548ef2d`, focused on what merged since audit 4 (`7c6ab3b`): security window, updater install, navigation keys, admin user/team/channel/integration pages. Nothing was built, run or measured; findings come from reading code. Paths are relative to the repository root.

## Ranked findings

### Bugs

**1. Shortcuts act under the Custom emoji window** (mtl-govl, P2; `src/ui_frame.rs:134,188`)
- **Impact:** `shortcuts` keeps its own list of open windows, and it lacks `emoji_mgr`. With Custom emoji open, Cmd+K opens the switcher on top, Cmd+Shift+L opens Browse, and Alt+Up/Down or the history keys change the channel behind it.
- **Fix:** add `emoji_mgr` now. Better, split `other_windows` (`main.rs:1483`) into "windows except switcher and search" plus those two, and use it in `shortcuts`.
- **The hand-kept lists:**

| List | Where | Drift |
|---|---|---|
| `other_windows` | `main.rs:1483` | the fullest one |
| shortcuts guard | `ui_frame.rs:134,188` | lacks `emoji_mgr`; line 188 repeats four terms already in it |
| notification-click guard | `drain_session.rs:123` | lacks team, profile/status, threads, pins, search, switcher; repeats `interact.open` (already in `chan_modal`). No lost input found: `open_channel` does not close the windows that hold edits and are missing |
| pinned/saved `top` | `pins.rs:368` | lacks post dialog, history, emoji, team, security, bookmarks. `threads.rs:495` already asks egui (`top_modal_layer`), which needs no list |

**2. Four rules for "the change may have been made"** (mtl-p223, P2)
- `api::may_have_happened` (`api.rs:542`): transport error or 500/502/503/504.
- `admin/hooks::no_answer` (`hooks.rs:333`), also used by `accounts.rs:113`: transport, 502, 504 only. A test pins 500 as a definite failure.
- `security::outcome` (`security.rs:159`): a second copy of the first.
- `admin/list::uncertain` (`list.rs:303`): anything but 4xx or 501.
- **Impact:** a 500 or 503 on creating a bot token or webhook reads as "failed". Retrying can leave a second live credential the admin never sees.
- **Fix:** `no_answer` and `outcome` call `may_have_happened`; update the test. About 6 lines removed.

**3. A download of a replaced release goes on** (mtl-ai7z, P3; `src/update_ui.rs`, `on_update`)
- **Impact:** `Install::Busy` is cancelled only when no release is found. If a newer one appears mid-download, the old one finishes and is offered as "ready to install", against the comment above the code.
- **Fix:** keep the version in `Busy` and compare it as `Ready` does.

### Delete or merge

**4. Audit 4's cleanup is still open** (mtl-kink): `chan_rev` beside `Tracked::stamp`, the two channel-close lists (`drop_team_view`, `open_channel`), two Details confirm blocks, two date windows, `StatsState::demo`, per-frame Forward labels.

**5. Password fields are wired by hand in three places** (`security.rs:321` `secret_field`, `admin/actions.rs:451`, `admin/accounts_ui.rs:265`)
- Each must remember `clear_undoer`. Move `secret_field` beside `Secret` and use it in all three. About 6 lines, and a fourth field cannot forget it.

### Size and docs

**6. Long functions and files grew again** (mtl-kink, mtl-8uld, mtl-9fw)

| Function | Now | Audit 4 |
|---|---|---|
| `worker.rs` `handle` | 786 | 676 |
| `channels.rs` `chans_ui` | 300 | 300 |
| `details.rs` `details_ui` | 296 | 288 |
| `main.rs` `App::new` | 236 | not listed |
| `post_view.rs` `draw_post` | 228 | not listed |
| `ui_center.rs` `center_panel` / `channel_header` | 200 / 180 | not listed |
| `security.rs` `page` | 178 | new |

Files over the 1500-line budget, tests excluded: `main.rs` (about 3100) and `api.rs` (about 2050). `security::page` splits naturally into one function per tab.

**7. README module table** (mtl-br8u): misses `security.rs`, `recall.rs`, `wsproxy.rs`; lists `desktop.rs` twice. `specs/061-channel-manage` still describes the Archived tab.

**8. Beads that look finished but are open:** mtl-6w3h (P1: size and sha256 are checked in `update_download.rs` and `update_install.rs`) and mtl-ff4v.8 (banner, install, rollback exist). The release rule "no open P1 audit bead" is blocked by the first. mtl-su11's `admin/confirm.rs` part is done (no `allow(dead_code)` left). Owner or their authors should verify and close.

## Fixed since audit 4

Unreadable scheduled list is an error; success messages use `notice`; `any_modal` is built on `other_windows`, which now counts team dialogs.

**Total:** about 90 lines removable (mostly audit 4's), no dependencies to drop. Fix 1 and 2 first.

**Not read:** most of the new admin pages' drawing code (`hooks_ui`, `config_fields`, `spaces`, `teams`), `markdown.rs`, `categories.rs`, `post_view.rs` changes, `threads.rs`, `wsproxy.rs`, `update-core`, `update-tool`, CI and packaging. No tests, clippy or benchmarks were run.
