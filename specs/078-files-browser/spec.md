# Feature Specification: The channel's file browser

**Status**: Merged into `next` (PR 169), not yet released (option B below; bead `mtl-tzyx`). Four hostile reviews so far (one before the first commit, three after); their findings are fixed and tested.
**Amends**: spec 054 (received files), only the "Files in <channel>" window. Saving, opening, the allow-list, the `DANGEROUS` list, the content check and burn-on-read rules of 054 and 071 stand unchanged.
**Pictures** (invented data): [before.png](before.png) (today's window, demo scene `files`), [mockups.png](mockups.png) (three options; source [mockups.html](mockups.html)), [chosen-grid.png](chosen-grid.png), [chosen-list.png](chosen-list.png), [chosen-selection.png](chosen-selection.png) (the built window, demo scenes `files`, `fileslist`, `filespick`).

## Problem

Today's window (`src/files.rs`, `files_ui`) is a 720 x 560 list. Seen in the owner's screenshot and in `before.png`:

| Seen | Cause |
|---|---|
| The buttons are the loudest thing in every row | up to five equally heavy buttons per row (Preview or Play, Copy public link, Save, Save as…, Open); their width is reserved first, the name gets what is left |
| Names cut to `EAFBC7F8-CCB5-4341-AD9F…`, most of the rest are `image.png` | the name has about 280 pt; it is cut at the end, so the extension goes first; the thumbnail that would tell two `image.png` apart is 44 pt |
| "1.2 MB · montag · Dec 25, 2026 11:52 AM" wraps onto two lines | a full date and time in a label that wraps, in the narrow text column |
| Every non-picture looks the same | one icon (`Icon::File`) for PDF, video, sound, archive, program |
| No way to find a file | no search, no filter, no sort; "Load more" 50 at a time, 500 at most |
| No way back to the conversation | the row knows its message (`Row::post`) but offers no link |
| One file at a time | no selection |

Also found while reading (not visible in a screenshot):

- Every row is laid out every frame, in view or not (500 rows: `perfbench` has the number), and a picture is asked for the moment its row is in sight, also while the list is being scrolled past it.
- A burn-on-read file's row says "view only" but offers no way to view it.
- A video is never offered **Play** here: the list does not keep the file's type, and `preview::can_play` wants `video/…`. (Added later, bead `mtl-p34s`.)

## What others do (from memory; not checked against a running copy)

- **Mattermost web app**: the channel header's "Channel files" button opens the right-hand sidebar with the file search for that channel: one row per file with a type icon or small thumbnail, the name, and one line "author · date · size"; a download button and a "⋯" menu (open in channel, copy link); a filter by type (documents, spreadsheets, presentations, code, images, audio, video); a click previews. No grid, no multi-select.
- **Mattermost desktop app**: the same web view; downloads go to a Downloads drop-down in the title bar.

What I could not verify: the exact menu wording and filter list of the current release, and whether the web app's list is virtualised.

## Options

| | A. One-line list in today's window | B. Larger window: grid or list, filters, selection | C. Main-screen view with a detail pane |
|---|---|---|---|
| Files are the content | names and dates readable; pictures still 32 pt | pictures are 176 pt tiles; the list is there for documents | same as B, plus a pane with the whole name and all actions |
| Finding a file | search only | search, kind, person, sort | same as B |
| Room at 900 x 500 (smallest window) | 720 x 420 | 860 x 420: three tiles a line, or eleven list lines | about 620 pt beside the menu |
| Chat stays in sight | dimmed behind | dimmed behind | not drawn; needs the "channel is not being read" rules of spec 075 (read marks, notifications, Esc order, shortcuts) for a place people visit for seconds |
| "Go to message" | closes the window | closes the window | leaves the screen: the same thing with more machinery |
| Work | small | medium | large |

**Chosen: B, and it stays a window.** The browser belongs to the open channel and is visited briefly: look, grab, go back to the message. A window keeps that channel behind it and closes with Esc; the screen pattern of the admin console is for a place one works in, and here it would mean hiding the very conversation the files came from and repeating spec 075's work on read state for no gain. What a screen would give, room, the window gets from `Size::Xl` (1000 x 760, shrinking with the app window). A alone leaves pictures unreadable; C's detail pane needs a "current file" that a single click cannot both select and preview. The tooltip, the menu and the list view carry what the pane would.

## Design (as built)

### Layout

- `Dialog` at `Size::Xl`. Toolbar line 1: search box (file names, focused on opening) and **Grid | List**. Line 2 (wraps): **All | Pictures | Video | Audio | Documents | Other**, **From anyone ▾** (the people who sent a listed file), **Newest first ▾** (By name, Largest first).
- **Grid** (default; the choice lasts for the session): tiles at least 176 pt wide, as many to a line as fit. A picture fills its box, cropped, never stretched. Anything else shows the icon of its kind (picture, video, sound, document) and its extension. Under it the name on one line, cut **in the middle** so the extension stays, and one line "size · date" that is short enough never to be cut.
- **List**: one 40 pt line per file: 32 pt picture or icon, name (takes the spare width, cut in the middle), size, sender, date in fixed columns. Nothing wraps.
- Dates are short ("Dec 25", with the year only when it is not this one); the full name, sender and date and time are in the tooltip and in the screen-reader name.
- A line under the list: "12 of 128 files", "loading more…", and with a selection "3 selected (1.6 MB)", **Clear selection**, **Save 3 files**. Save progress and results stay where they were (`note_row`), now with a "N more waiting" line and **Cancel all**.
- No new colours, fonts or dependencies: `pal()`, `kit::segmented`, `kit::search_field`, `kit::menu_item`, `kit::empty_state`, `kit::banner`; three icons added to `icons.rs` (Picture, Video, Sound).

### Actions: one on click, the rest in a menu

| File | Click, Enter or Space | Menu ("⋯", right-click) |
|---|---|---|
| Picture, text or code, PDF | Preview (the viewer) | Preview, Open*, Save, Save as…, Go to message, Copy public link**, Select |
| Sound, and video (by the server's type), up to the size in Settings, where the player runs | Play | Play, Open*, Save, … |
| Other type on the Open allow-list (`.docx`, a video too large to play, …) | opens the menu | Open, Save, … |
| Anything else (archives, old Office formats) | opens the menu | Save, Save as…, Go to message, … |
| Program, script, installer (`DANGEROUS`) | opens the menu | Save, Save as…, a warning line, … (never Open) |
| Burn-on-read file | opens the menu | a line saying where to view it, Go to message |

\* only where `files::can_open` allows it, as today. \** only where the server has public links on.

- **No click hands a file to another program** (decided after the review, 2026-12-26; `docs/decisions.md`): the first build opened a `.docx` or a video on one plain click, where the old window and a message's attachment need the labelled **Open**. Now such a file shows its menu, and **Open** is one more click. The owner can reverse it.
- **Go to message** closes the window and jumps (`jump_to`), as a search result does.
- **Selection**: Cmd/Ctrl+click or the menu's **Select** picks a file; Shift+click adds the range from the last one clicked (only that file when no click began the selection) and never deselects; Cmd/Ctrl+A picks all that are shown. While something is selected a plain click selects too. Burn-on-read files cannot be selected, and a file that a search or filter hides is deselected, so **Save N files** saves what is in sight. It saves them to Downloads three at a time (they take at most three of the four places, so one single Save or Open can start meanwhile; a second one is refused with "Four files are being saved already. Wait for one to finish.", as before), the rest wait; what a single save said meanwhile (a failure, a file that could not be marked as downloaded) stays in the line, also when the batch refuses a file or a second **Save N files** is added to it (a file that already waits or runs in a **Save N files** is not taken a second time; one that is on its way for a single Save, Open or Save as… is tried when its turn comes: if it is still on its way then, it is refused and counted as not saved; if that single save has finished, it is saved again under the next free name, "A (1)", and counted as saved); one line at the end says how many were saved and how many failed or were cancelled, and how many could not be marked as downloaded, and names the first failed download with its reason. It stays beside later messages until Dismiss, the start of the next Save, Save as… or Open (a refused one leaves it), or leaving the channel; files whose download failed are selected again if nothing else is. No question is asked first: the button says how many files and the line beside it how many bytes.

### Keyboard and screen reader

- Tab order follows the picture: search, view, kinds, person, sort, then the files in order, then the selection buttons. A file's "⋯" is the Tab stop after it only while that file has the focus, so a line of five tiles is five stops, not ten.
- Arrow keys move between files by the list's own order (left, right, a line up or down), Home and End go to the first and last; the target is scrolled to and takes the focus when drawn, also when it was far out of view. Enter and Space are the click, Cmd/Ctrl+Enter selects. A click gives the file the keyboard, so the arrows and Cmd/Ctrl+A go on from it. While a menu is open the keys are its own, however it was opened (Enter, a click, a right click, a click on "⋯"): the file or its "⋯" takes the focus and gives up its hold on the arrows, which then move between the menu's lines; Esc, or a line picked with Enter or Space, puts the keyboard back on that file. Enter or Space straight after a right click, with the focus still on the file, only closes the menu. While another window is open over this one (the viewer, the player, a link's question) nothing in the window has the keyboard (what is typed would land in the search box, and Tab could not leave it); the dialog gives it back when that window closes, to the file that was previewed or played.
- Focus is a 2 pt accent outline on the tile or line; a selected file has an accent outline, a tint and a tick (not colour alone).
- A file is read as a button with its selected state: "image.png, picture, 1.2 MB, from ivy, Dec 18, 2026 12:20 AM, 12 of 500", with ", program or script: only Save" or ", burn-on-read: view it at its message" before its place. "⋯" is "Actions for image.png". The count line is a polite live region, so a filter's result is announced; its spoken text changes only when loading has settled, not with every page.

### States

Loading ("Loading…"), empty channel ("No files in this channel"), nothing passes the filter ("No files match", **Clear filters**; while older pages are being fetched, "Looking through older files…"; when that has stopped and more remain, "No files match among those loaded so far" with **Load more** below), error (banner with the reason and **Retry**, as before), a server that lists only its newest 100 (the note as before).

### 5,000 files

- The window keeps up to 5,000 rows (was 500; a row is a few hundred bytes, about 2.4 KB with the longest names a hostile server can send: 12 MB in all). The next page of 50 is fetched when the end of the list comes into view, one request at a time; an error stops it until **Retry**. A page that adds no new file is not followed by another unasked (a server that repeats itself would be asked for ever): a **Load more** button takes its place.
- Measured (`perf_lists` in `src/perfbench.rs`, release build, Apple M-class, 2026-12-26): the open window with 5,000 rows costs about 0.08 ms a frame over the closed one (0.286 against 0.205 ms with 500 messages loaded, 0.356 against 0.277 ms with 3,000).
- What passes the filter is worked out once per change (`arrange`: rows, filter, sort, or a name that arrived), not per frame.
- Only the lines in view are laid out (`ScrollArea::show_rows`); a file's widget id is made from its file id, so focus stays with the file while lines come and go.
- A picture is asked for only for a tile in sight and only while the list stands still (a list being scrolled passes pictures nobody looks at), and at most 4 are on their way at once: what is scrolled past before its turn is never fetched.
- The window's pictures have a cache of their own (`Pics::tiles`, beads `mtl-wzhg`, `mtl-rn2r`), apart from the message list's and the viewer's: a grid tile is the server's preview shrunk to 384 px (at most 590 KB), a list line the server's thumbnail (`/files/{id}/thumbnail`, 120 x 100: enough for 32 pt, too small for a tile). The 80 drawn last are kept (47 MB at most), and all go when the window closes. A click therefore fetches the preview again for the viewer.
- The kind, sender and sort filters work on the files loaded so far. A search of two characters or more is also asked of the server (`files/search` with the words as `word*`, operators taken as text; 0.4 s after the last change, one request at a time, its first page only): its files join the loaded rows, and the box still shows those whose name contains the text. No pages are walked unasked for a search, unless the server's search failed (the count line says so, with **Retry search**); **Load more** stays for older files. The box filters by the same words as the server takes (every word, anywhere in the name). Rows only a search brought leave when the box is cleared. With a filter that matches little, the end is in view: three pages are fetched unasked, then **Load more** asks (and fetches up to three more after its own). The count starts again when the filter changes or the view fills.

### Security (unchanged, and tested)

- Nothing is opened that `can_open` refuses: no click opens anything (`primary` has no Open), the menu has no Open line for it, and `file_start` and `open_with_system` still check for themselves.
- Names: `Row::name` is cleaned when the answer is read (`parse_page`) and kept whole, up to 300 characters like `raw_name`; it is cut in the middle only where it is drawn on one line; every painted name, tooltip and screen-reader name uses it; the saved name still goes through `safe_name`.
- Burn-on-read on a server with a search engine: its database search leaves these files out, the engine does not (`searchlayer/file_info_layer.go`: every attached file is indexed). Where the feature is offered, a row whose message is not held is locked like a burn-on-read one until `POST /posts/ids` has said it is not (`check_posts`); one the answer leaves out stays locked. A failed request shows **Check again**; an id already asked about is not sent twice.
- Burn-on-read: such a file offers only **Go to message** (no preview, Open, Save, link or selection); `file_start` refuses it whatever asks; its row leaves with its message (`drop_row`, `drop_rows_of`), and a selection or filter result is rebuilt then.
- Saves: every save, also each of a "Save all", has its line with Cancel; **Cancel all** drops the waiting ones and ends the running ones; sign-out and quit clear the queue.
- Pictures come only from the signed-in server's `/files/{id}/preview` and `/files/{id}/thumbnail` (`Key::Tile`, `Key::Thumb`), with the same checks as the message list's: a burned message's file is not asked for, its tiles are dropped and a late answer is ignored.

## Left out (follow-ups)

- **Making video posters.** A poster costs a download of up to 16 MB per video, so the window shows one only when the message list has made it already (`mtl-p34s`); otherwise the tile has the kind icon.
- Further pages of the server's search matches (only the first is taken).
- The view choice is not saved across restarts; no sort by clicking a list heading; no Page Up / Page Down.

## Tests

`src/files/browser.rs` (pure rules and the window at 1280 x 800): kinds and what a click does (nothing dangerous is ever Open, burn-on-read offers no click action); filter and sort; arrow keys; short dates and the picture crop; a click previews a PDF, opens a menu with Open for a `.docx` and one without for a program, and under the viewer the window gives up the keyboard; a search with no match stops after three pages and **Load more** goes on; 5,000 files draw and ask for pictures only for what is in view, and End reaches the last; selecting with Cmd, Shift, plain clicks and Cmd+A after a click, a filter that deselects what it hides, "Save all" three at a time with one line at the end that keeps what a single save said (also past a refused file and a second "Save all"), and Cancel all; Enter and Space on a `.docx` in grid and list show the menu and open nothing, the arrows then move in the menu and Enter acts on that file, Esc returns to it; the keyboard returns to the file when the viewer closes, and stays out of the window under the player; a search typed in the box restarts the page count, and the spoken count does not change while pages load; a menu opened by a right click or by a click on "⋯" has the arrows and Enter; the keyboard returns to the file when the player closes; a file that waits is not queued twice; a long result line stays inside the window. `src/files/tests.rs` keeps the burn-on-read, paging and saving tests. One server test opens this window: `files_are_sent_looked_at_and_saved_unchanged` in `src/testserver/finding.rs` calls `open_files` and waits for the painted texts "Files in Integration test" and "blob.bin". Both are still painted as whole texts (the dialog's title; a name that fits its tile is laid out uncut), so the test was not changed; it clicks nothing in the window. It needs a run on the test server.
