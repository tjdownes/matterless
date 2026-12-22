# Ponytail audit, 2026-12-22

Read-only audit of `next` at `55476ff`. Open: beads mtl-qq3k (admin pager), mtl-b5yi (confirm dialog), mtl-9fw and mtl-8uld (long functions).

Ponytail audit of `origin/next` at 55476ff. Line savings are estimates from reading the code, not from a trial refactor.

The main duplication is in the three Admin pages, which were built in parallel. Paths are relative to the repository root.

| # | Where | Merge or delete | Lines saved | Risk |
|---|---|---|---|---|
| 1 | `src/admin/users.rs:198-254`, `teams.rs:131-187`, `channels.rs:130-183` | The same state struct, `reset`, `ask_list`, `ask_detail` and `apply` appear three times. Make one `Pager<Query, Row, Detail>` in a new `admin/list.rs`. Store the detail as `Option<Result<Detail, String>>`, as Channels already does. `cut` and `unpaged` become one note field. | about 80 | Medium-low. The rule that drops stale answers must stay exactly as it is, with its tests. The copies already differ: Users lacks the `open.is_some()` check that Teams and Channels have on a detail error (harmless today). |
| 2 | `users.rs:303-367,449-494`, `teams.rs:206-249,271-311`, `channels.rs:212-257,280-304` | Share the search box, the error/retry/loading/"Showing x to y" block, the pager, and the back button plus two-column grid. Move `cl`, `ms`, `when`, `day`, `dash`, `page_of`, `table` and `friendly` out of `users.rs` into the same `list.rs`. | about 70 | Low. Keep each page's own empty-list text. Users hides the pager while searching. |
| 3 | `src/rowmenu.rs:541-581`, `teams.rs:621-646`, `teamdlg.rs:498-514, 592-607, 694-721`, `main.rs:1343` | Each hand-builds the same confirm dialog (body, verb button, Cancel, close). Add one `kit::confirm(ui, id, title, verb, danger, enabled, body)` returning `Option<bool>`. Leave `channels.rs:864` (typed word) and `massmention.rs` alone. | about 40 | Low to medium. Button order, the `busy` state and `keep_on_backdrop` must not change. I did not read the `main.rs` delete dialog in full. |
| 4 | `src/admin/channels.rs:193-201` and `users.rs:310-329` | Change `combo` to take `&[(T, &str)]` and use it for both Users dropdowns. | about 14 | Low |
| 5 | `src/admin/mod.rs:104-158, 179-197, 215-232` | The three-page `reset` block appears twice, so make it `reset_pages()`. Merge the three `demo_admin_*` into `demo_admin(page)`. Return one `PageAsk` enum instead of the three `ask*` variables. | about 25 | Low |
| 6 | `teams.rs:105`, `channels.rs:109`, `users.rs:181`; `title()` at `teams.rs:253` and `channels.rs:261` | Keep one `reason()` and one `title()`. | about 10 | Low |

Total: about 240 lines, no dependencies removed. Do 1, 2, 4 and 6 as one change before the next Admin page is built, or it becomes a fourth copy.

**Function length (no line savings; budget is 100 lines and complexity 25)**
- `src/channels.rs:598` is now 251 lines (171 in audit 2). `src/worker.rs:364` is 595 lines (537). Beads mtl-9fw and mtl-8uld already cover these.
- `src/ui_center.rs:213` is 180 lines. `ui_thread.rs:31` (144), `ui_sidebar.rs:141` (132), `ui_compose.rs:38` (131) and `ui_center.rs:68` (130) are also over.
- `src/api.rs:1425` has complexity 28 in non-test code. Audit 2 found no such case outside the three large functions.
- `main.rs` is 3779 lines (3406 after the split) and `categories.rs` is 1831, both over the 1500-line budget.

**Already known, so not counted**
- mtl-8hsn and mtl-sppe are two beads for the same text-helper merge, so close one. `admin/users.rs:82` `cl` is one more wrapper to fold into it.
- `src/admin/confirm.rs` (190 lines) is still used only by its own tests, as audit 2 noted.
