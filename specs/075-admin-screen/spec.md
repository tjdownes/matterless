# Feature Specification: Admin console as a main-area screen

**Status**: Built (bead `mtl-2jx9`); the owner chose A, with Esc on a list leaving the console. See "As built". Mockups: [mockups.html](mockups.html) (open in a browser; invented data).
**Amends**: spec 060 FR-001 (the console is a window like Settings) and FR-002 (fixed window size). All its other requirements stand, in particular FR-020 and FR-036 (confirmations), FR-025 (secrets) and FR-026 (hostile data).

## Problem

The console is a fixed 720 x 560 dialog. On a real server:

| Seen | Cause |
|---|---|
| Filters and table columns run past the right edge (Users, Channels) | `list::list` puts search and filters in a `ui.horizontal` that does not wrap (about 500 pt where about 450 are usable); the page widens and `table()` takes the widened `available_width()`. Found by reading the code; it matches the screenshots. A wider container alone would only hide it until the window is small. |
| Names, roles, log messages and callers cut off | Columns are fixed shares of the width, with no minimum and no way to drop one. |
| Two scroll areas in a small box | A table of fixed height 340 inside a scrolling page. |
| "Export user report" above the page title | `export_bar` is drawn before `users::view`. |

Also found while reading (not visible in the screenshots):

- Esc, the close button or a click outside closes the console and **silently drops unsaved settings edits** (the dialog uses neither `.dirty()` nor `.keep_on_backdrop()`).
- A table row with keyboard focus looks no different (`table()` paints only hover).

## Options

| | A. Main-area screen | B. Wider / resizable modal | C. Separate OS window |
|---|---|---|---|
| Room at 900 x 500 (minimum window) | 616 pt of page | `Size::Xl` gives 860 x 460, 140 pt wider than today, minus the menu | as large as the user drags it |
| Room on a big window | all of it | capped at the dialog size; resizing is not something egui's `Modal` does | all of it |
| Chat beside it | no | no (dimmed) | yes |
| Per-frame cost | page only; chat is not laid out | chat and page | two viewports: immediate ones repaint each other (egui 0.38 `viewport.rs`); deferred ones need `'static` closures and the admin state behind `Arc<Mutex>` or channels |
| Work | medium | small | large: theme, text size, focus, confirmations, demo screenshots and window lifetime all need a second path |

**Recommendation: A.** It is the only option that fixes the small window, it is cheaper to draw than today, and it needs no new state sharing. B is the fallback if the owner wants the least change; step 1 below fixes the overflow in either case. C only pays off if administering while chatting matters.

## Design (option A)

### Layout

- The rail stays. An admin menu (220 pt: "Back to chat", title, the same collapsible categories) **replaces** the channel list. Channel header, bookmarks, messages, composer and thread panel are not drawn.
- Page: a pinned header (title or "‹ Users" + name, server name, close), a pinned toolbar that wraps, **one** scrolling body, a pinned footer (pager, or Save/Discard). A status line in the footer shows `self.status` (today it lives under the composer, which is not drawn).
- Breakpoint, in points (so the text size setting counts): window narrower than 800 pt: no menu column; "‹ Chat" and a page picker sit in the header. Narrow only happens with a larger text size or a window forced below the minimum.
- No split view or side detail panel: a row opens its detail in place of the table, as today.

### Page types

- **Tables** (Users, Teams, Channels, Bots, hooks, commands, permissions, logs): each column has a minimum width, a flex weight and a priority. While the minimums do not fit, the column with the highest priority number is left out; its value stays in the hover text, the screen-reader label and the detail view. The table takes the height left.
- **Detail views**: one column, at most 640 pt wide; account actions, then destructive actions under their own heading; teams and sessions below. Buttons wrap.
- **Settings forms**: at most 640 pt wide, `kit` fields (with `mtl-i6wm.3`), a pinned bar with "N unsaved changes", Discard and Save changes. A menu entry with unsaved edits gets a dot. Edits survive page changes, except typed secrets, which are dropped on leaving the page: a page change that would drop one asks first.
- **Logs**: Message takes the spare width; Caller is the first column dropped. Activating a line opens it in full below the row, with Copy.
- **Statistics, Edition**: tiles that wrap to the width; All Settings and Feature Flags wrap their values.
- **States**: loading, empty, error with "Try again", and one read-only banner at the top of the page.

### Leaving, Esc, and the chat behind

- `admin_modal()` stays true while the screen is open. So app shortcuts, paste, dropped files and composer focus stay blocked as they are today.
- Ways out: "Back to chat", close, a team on the rail, `Cmd/Ctrl+K`, a clicked notification, Esc from a list. Other rail buttons leave first, then do their job. One function does the leaving. Because of the line above, `Cmd/Ctrl+K` and `on_open_channel` (which today refuses with "close this window first") must call it explicitly, also when the notification is for the channel already open behind the console.
- "Unsaved" means settings edits, a half-filled new user, bot, webhook or command form, an open user or space edit, and a new token still on screen (it cannot be shown again). With any of these, leaving asks "Discard changes?" and stays until answered. The navigation that asked is not replayed (shortcut: repeat the click; replay it if that annoys).
- Esc: popup, then confirmation, then detail back to list, then leave. Esc in the console never marks a channel read.
- Leaving calls `reset_pages()` as closing does today: user data and typed secrets are dropped. Sign-out, a lost session and revoked permission do the same; revocation also says why in the status line.
- **The hidden channel is not "being read".** While the screen is open, the open channel and thread count as not visible: no `Cmd::Read` for arriving posts, no thread-seen, notifications and mention counts as for any other channel. On leaving, mark it read unless the user had marked it unread. This needs one `chat_visible()` used by: `on_posted` (both the read call and the unread/mention counting, which today is only the `else` of "is the current channel"), `on_members` (which drops the current channel's counts), the `auto_read` after a reconnect, `maybe_notify`, `thread_seen` (check that `thread_loaded` goes through it), the screen-reader announcement in `banners` and the filters in `notifprefs.rs`. Mark read only when the way out actually shows that channel: not when leaving for another team or channel, on revocation or on sign-out. (The modal today marks it read while dimmed; the screen hides it entirely, so that is no longer defensible.)

### Keyboard and accessibility

- On opening, focus goes to the current menu entry (to the page picker when there is no menu); on leaving, back to the message box (`refocus_box`, unchanged).
- Menu: Up/Down as today. Tables: Up/Down/Home/End move the focused row and scroll it into view, Enter or Space opens; a visible focus ring. Back from a detail focuses the row that was opened.
- Tab order: menu, header, toolbar, body, footer. Every control keeps an accessible name; header cells are labels; colour never carries meaning alone ("changed" and a dot, "Deactivated" as text).
- Table rows become 36 pt high, as `design-system.md` asks (today 26).
- Hit areas at least 28 pt, contrast as in `design-system.md`, both themes and the Mattermost presets (colours only from `pal()`).

### Confirmations

Unchanged: the same `Confirm` dialog over the screen, a typed word for permanent or mass actions, Enter never confirms by accident, and each keeps the check it makes when the button is pressed (`still_allowed` for users, teams and channels, the permission checks in `show_admin` for the rest).

### Per-frame cost

Tables stay virtualised (`show_rows`); column choice is a handful of additions per frame; only one log line is ever expanded; no new requests, threads or caches. With the chat not laid out, a frame should cost less than today (to be measured in step 3 with the frame benchmark in `docs/audits/README.md`). To check in step 3: the message list keeps its scroll position across a visit.

## Build plan

Built as one branch.

1. **Fix what is broken, in today's dialog**: wrapping toolbar, export button under the title, visible row focus, and ask before unsaved edits are dropped. Test: draw every admin page headless at the smallest size and at zoom 1.3 and assert nothing is wider than its area.
2. **Separate the page from the shell**: split `show_admin_window` into page drawing and frame. No visible change.
3. **The screen**: menu in place of the channel list, pinned header and footer, status line, narrow layout, the split of `list::list` into toolbar, body and pager (a single scrolling body needs it), leaving rules, `chat_visible()`. Replace the two fixed-size tests in `admin/mod.rs` with layout tests; add tests for the read/notify rules. Update help, README, changelog, `design-system.md` (Admin leaves "Large") and spec 060 FR-001/002.
4. **Tables**: column minimums and priorities (pure function, unit-tested), fill the height, keyboard rows. New demo screenshots.
5. **Other pages**: forms, logs with the expanded line, detail views, statistics tiles.

## As built

Differences from the design above:

- The header holds only the close button and the server (plus "‹ Chat" and the page picker when narrow); each page keeps its own title.
- A page is one scroll area: a table pins its header row in it, and the pager or Save/Discard sit in a bar at the bottom. `list::list` was not split.
- The Users export and add/revoke buttons are under the page title.
- A team cannot be changed on the webhook and command pages while a form has unsaved text.
- Step 1 was not built as a dialog fix first.

Frame benchmark (`perf_dialogs`, release, headless, demo admin with no data loaded): steady frame 0.31 ms as a dialog, 0.09 ms as a screen.

## Open question

Should Settings move to the same kind of screen later? (Not part of this spec; it fits its dialog today.)

## Out of scope

New admin pages, sorting columns, resizable or user-chosen columns, several servers side by side.
