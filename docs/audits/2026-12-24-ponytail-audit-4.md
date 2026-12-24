# Ponytail audit, 2026-12-24

Read-only audit of `next` at `7c6ab3b`, focused on what merged since 2026-12-22. Nothing was built, run or measured. Line savings are estimates from reading the code. Paths are relative to the repository root.

## Ranked findings

### Bugs

**1. An unreadable scheduled list reads as "nothing scheduled"** (`src/api.rs:1016-1018`, `src/scheduled.rs:178-207`)
- **Impact:** `Client::call` turns a cut-off or non-JSON 2xx answer into `Null` (`api.rs:1276`), and `parse(Null)` gives an empty list. The sidebar entry then vanishes silently. Edit and Send now report "no longer scheduled: it was already sent or deleted", so the user may believe a waiting message went out.
- **Fix:** have `Client::scheduled` return an error unless the answer is an object, as `admin/stats.rs` already does for its answers. Add a test for `Null`.

**2. Success messages are drawn in the error colour** (`src/forward.rs:19-21`, used at `src/ui_compose.rs:62`)
- **Impact:** `status_color` guesses from the text and knows only a few success strings. These all show red:
  - "Profile saved." and "Picture changed." (`profile.rs:254,286`)
  - "Restored # … " (`channels.rs:573`)
  - "Team … was created." (`teamdlg.rs:792`)
  - "The group message is now the private channel …" (`details.rs:433`)
  - "The channel is now private/public." (`details.rs:397-402`)
- **Fix:** add one `notice(text)` that remembers the text as a success. `status_color` is then muted for that text or one ending in `…`, and the prefix matching goes.

### Delete or merge

**3. `chan_rev` duplicates the new `Tracked` stamp** (`src/main.rs:537`; bumps in `channels.rs`, `details.rs`, `dm.rs`, `permalink.rs`, `drain_posts.rs`)
- **Impact:** there are two change counters for `channels`. One is bumped by hand at about 9 sites, and a forgotten bump leaves categories, the DM window or Browse stale.
- **Fix:** delete the field and bumps, and compare `self.channels.stamp()` at `categories.rs:684`, `dm.rs:205` and `channels.rs:733`. About 15 lines.
- **Risk:** the stamp also moves when a new message updates `last_post_at`. Those three consumers would then recompute once per such change (not per frame).

**4. `other_windows` repeats `any_modal` and has drifted** (`src/main.rs:1247`, `:1424`)
- **Impact:** two copies of a 19-term condition. `other_windows` omits `team_modal()`, so it does not stop the admin console, custom status or notification dialogs from opening over a team dialog. I did not reproduce this. For video, `youtube::covered` probably hides the effect.
- **Fix:** add `team_modal()` to `other_windows`, and make `any_modal` be `self.other_windows() || self.yt.is_some()`.

**5. "Close everything for this channel" is written twice** (`src/main.rs:1627` `drop_team_view`, `:1849` `open_channel`)
- **Impact:** viewer, player, dialogs, pickers, pins, files and composer state are cleared by two hand-kept lists. Every new window must be added to both, and burn-on-read privacy depends on it.
- **Fix:** one `close_channel_windows()` that also stashes the draft and attachments, called by both. About 20 lines. Keep the team-only clears where they are.

**6. Details has two inline confirm blocks** (`src/details.rs:217,233,606-622,689-702`)
- **Impact:** `confirm: Option<(Person, MemberAct)>` and `manage: Option<Manage>` each have their own banner, two buttons and cancel flag. Both can be open at once.
- **Fix:** add `Manage::Member(Person, MemberAct)` and keep one block. Member actions must still use `member_busy`. About 20 lines. Do it with mtl-b5yi (`kit::confirm`), since Scheduled added another confirm window.

**7. The "pick a date and time" window exists twice** (`src/forward.rs:158-172`, `src/scheduled.rs:497-510`)
- **Impact:** Remind and Schedule share `when_field` but each build the same dialog and footer.
- **Fix:** one `when_dialog(ui, id, title, verb, banner, when, at)`. About 12 lines.

**8. `StatsState::demo` is not needed** (`src/admin/stats.rs:220-231`)
- **Impact:** demo mode already answers each stats request with `demo_answer` as the page asks (`admin/mod.rs`, `show_admin_window`), so there is a second fixture path.
- **Fix:** delete it, make the `_` arm of `demo_admin` do nothing, and drop the last lines of `pages_ask_once`. About 17 lines. I did not check this against the screenshot scenes.

### Speed

**9. The Forward window labels every channel on every frame** (`src/forward.rs:183-187`)
- **Impact:** while a public message's Forward window is open, all live channels are labelled (cloned) and filtered each frame. This is the same pattern as mtl-m7zf (switcher, 1.3-1.8 ms at 3500 channels). Not measured here, and probably inside the 8 ms budget.
- **Fix:** keep the rows in the dialog and rebuild them when the query or `channels.stamp()` changes, or add this site to mtl-m7zf.

### Size and docs

**10. Long functions and files keep growing**
- **Impact:** the budget is 100 lines per function and about 1500 per file.

| Function | Lines now | Lines in the earlier audit or bead |
|---|---|---|
| `worker.rs:369` `handle` | 676 | 595 |
| `channels.rs:716` `chans_ui` | 300 | 251 |
| `details.rs:499` `details_ui` | 288 | 238 |

- `main.rs` is 3790 lines, `categories.rs` 1835, and `api.rs` 2448 (1425 was its complex function's line at the last audit). I found no open bead for splitting `api.rs`.
- **Fix:** update mtl-9fw and mtl-8uld with these numbers. In `chans_ui`, move the Browse and Create arms into two functions. File a bead to move `api.rs` calls into `api/` by area (files, channels, posts).

**11. The channel spec still describes the removed Archived tab** (`specs/061-channel-manage/spec.md:14-15`)
- **Impact:** Browse now has a Channel type filter, and Create is a separate form. The audit rules require specs to move with the code.
- **Fix:** rewrite User Story 3 to match `docs/help.md:343`.

**12. Three new modules are missing from the README module table** (`README.md`, architecture table)
- **Impact:** `recall.rs`, `update_download.rs` and `wsproxy.rs` are not listed.
- **Fix:** add one row each.

## Already tracked, so not counted
- **Text squeeze-and-cap copies** (mtl-sppe, mtl-8hsn, still two beads for one job): `channels.rs:151` and `cards::line` add to them.
- **`update_download.rs`:** nothing calls it yet, and it sits behind a file-wide `allow(dead_code)` with its `shortcut:` note until mtl-ff4v.8.
- **`admin/confirm.rs`:** still has no production writer (mtl-su11).

**Total:** about 85 lines removable, no dependencies to drop. Fix 1 and 2 first, then 3 to 5.

**Not read:** most of `drafts.rs`, `sidebar.rs` painting, `categories.rs`, `post_view.rs`, `teamdlg.rs`, `permalink.rs` parsing, `cards.rs` drawing, the Users, Teams and Channels admin pages after the Pager merge, the updater crates, CI and packaging. No tests, clippy or benchmarks were run, so security and speed get their own audits.
