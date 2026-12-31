# Dialog design system

Rules for every window that opens over the app. Code: `src/dialog.rs` (the frame) and `src/kit.rs` (the parts). Findings that led to it:
`docs/design/dialogs-audit.md`. Aim: calmer, tighter and more consistent than the Mattermost web client's modals (which mix three
header styles and put the primary button first in some and last in others): one frame, one close button, one button order, fixed sizes.

## Tokens

Spacing scale (points): `SP_1 = 4`, `SP_2 = 8`, `SP_3 = 12`, `SP_4 = 16`, `SP_6 = 24` (`kit::sp`). Nothing else: if a gap needs another number,
the layout is wrong.

| Token | Value | Use |
|---|---|---|
| Radius: dialog | 20, one corner 4 | the dialog frame; the sharp corner points at the target (top left when centred) |
| Radius: control | 6 | fields, dropdowns, rows, chips |
| Radius: pill | 999 | buttons, segments, switches, badges |
| Type: title | 20, strong | dialog title |
| Type: section | 14, strong | section header inside a dialog |
| Type: body | the egui Body size | everything else |
| Type: caption | 12, muted | subtitles, helper text, hints, meta |
| Icon | 16 / 20 / 24 | inline / button / empty state |
| Control height | 28 / 32 / 36 | compact row action / button and field / footer button |
| Hit area | at least 28 x 28 | every clickable thing (icon buttons are 28 square) |

Colours come only from `pal()` (`settings::Palette`); no `Color32` literals in dialogs. Semantic roles:

| Role | Token |
|---|---|
| Dialog surface, stroke | `panel`, `border_strong` |
| Halo, lit ring and line | `accent`; `danger` when the action destroys. Ring and line lie on a `panel` casing, which gives them their contrast on any veil |
| Page behind (list rows hover) | `strong` at 8 to 10 percent |
| Text: primary, body, secondary, caption | `text`, `body`, `muted`, `faint` (faint is for hints and disabled only; it is checked at 4.5:1) |
| Primary action | `accent` fill, `on_accent` text |
| Destructive action | `badge_bg` fill, `on_badge` text (5.4:1) |
| Error, warning, success, info | `error`, `warn_*`, `online` (green), `accent`; banners use the colour at 14 percent as the fill |
| Focus ring | `accent`, 2 pt, inside the control |
| Disabled | 40 percent opacity, no hover, no pointer |
| Overlay (veil) | black at 170/255 (dark) and 90/255 (light), painted by `tether::dim` with a hole for the target. The picture viewer and video player keep 150 and 70 (`motion::modal`) |
| Depth | shadow 18 down, 48 blur |

## Dialog anatomy

```
+--------------------------------------------+
| Title                                  [x] |   header: 16 pad, title 20 strong, optional caption under it, close icon top right
| caption                                    |
+--------------------------------------------+   1 pt separator (fixed sizes only)
| body (scrolls when it does not fit)        |   16 pad (4 on top without a separator), SP_3 between blocks
|                                            |
+--------------------------------------------+   1 pt separator (fixed sizes only)
| hint text                  [Cancel] [Save] |   footer: pinned, right-aligned, 12 pad, SP_2 between buttons
+--------------------------------------------+
```

- **Settings.** `Dialog::side` gives a rail of round 44 pt nodes down the whole left edge, left of the header; each has a tooltip, its
  section's name as accessible name and a focus ring. The preview beside Display never takes focus.
- **Target (Tether).** A dialog that acts on something drawn on screen names it (`.target(tether::key(kind, id))`). It stays lit
  with a 2 pt ring, and a line with a dot at each end ties it to the card, which stands 36 pt beside, below or above it (a narrow target is
  answered sideways, a wide one up or down) and never over it. Out of view, deleted or no room: centred, no line, nothing lit. The lit
  thing cannot be clicked: a click there is a click outside. A destructive card does not move once it has opened (messages coming
  in cannot shift Delete under the pointer): only the line and the lit thing go when they can no longer be drawn.
- **Header.** Title and optional caption on the left, the icon close button (`icons::Icon::Close`, accessible name "Close", tooltip
  "Close (Esc)") in the top right corner. No text "Close" buttons, no "Esc to close" lines.
- **Body.** Scrolls inside the frame when the content is taller than the window; it never pushes the footer off screen. Fixed size
  dialogs give the body the exact remaining area (no wrapper scroll): the caller uses `settings::side_pane` / `page_pane` or its own
  `ScrollArea`.
- **Footer.** Present when the dialog has a decision to make. Order, left to right: hint (caption, optional), secondary (Cancel),
  primary or danger. The primary is always last (rightmost). One primary per dialog. A dialog that applies changes at once (Settings, Saved,
  lists) has no footer.
- **Sizes.** Small 420 wide (confirms, status, notifications), Medium 560 wide (forms, lists; the web client's are about 525), Large 720 x 560, Xl 1000 x 760 fixed (Saved,
  Pinned, Files). Small and Medium are as high as their content up to the window (minus 40). All sizes shrink to a small window (never narrower than 420; a fixed height may shrink to 200 so the footer stays on screen and the body scrolls) and are
  measured in the units of the default text size, so the Text size setting does not resize them.
- **Height.** Fixed (`.height(h)`, or Large and Xl) where there are tabs or a browser: Settings, Security, Browse channels, Saved, Pinned,
  Files, team settings, invite, Threads, the emoji picker. Content that is stable once open is sized by it. A list that loads or filters
  takes `.grow(true)`: the fixed height is then the most, the window grows with the list and never gets lower while open. It stays centred, so growing does move its top up and its footer down. A list inside must shrink to its rows (`auto_shrink([false, true])`).
- **Scroll edges.** An edge with more behind it fades into the panel (egui's scroll fade at full strength, set by the dialog frame). Nothing
  to click or repaint. `a11y::reveal` and `kit` rows bring a focused control clear of it.
- **Behaviour.** Esc closes (and cancels: it never saves). A click on the backdrop closes unless the dialog holds editable input or unsaved text
  (`.keep_on_backdrop()`: channel details, Create channel, profile edit, custom status, category name, typed-name confirms, Notification preferences). Enter triggers the default action only when it is safe: never for a destructive action, and in a text field only
  where the field is the whole question (status text, search). Initial focus: the first text field, or nothing for confirms (so a stray
  Enter does nothing). Tab order is visual order (`Parts::footer` turns the footer round, which is drawn from the right), except that the close button comes first (it is first in the tree). Focus stays inside the dialog (egui `Modal`).
- **Motion.** In `BASE` (0.16 s) the veil fades in and the card slides 14 pt (out of its target's side, or up into the middle) while the
  line grows to it; instant under Reduce motion; closing is instant. Nothing repaints once it has arrived. No other animation inside dialogs except hover fades (`motion::hover`).

## Parts (`kit.rs`)

- **Buttons**: pills without a border: `primary` (accent, 32 high, 36 in a footer, min width 72), `secondary` (raised fill), `danger` (`badge_bg`). Disabled while busy. A footer holds actions only, never a way to another window.
- **Check boxes and radios**: inside `kit::outlined` (an outline at 3:1 in every theme, the mark in the link colour).
- **Dropdown**: `kit::dropdown`, styled like a field, its popup too.
- **A two-line row's text**: `kit::lines`, centred beside the row's button.
- **Confirm** (`kit::confirm`): a question with one action and Cancel; every plain yes/no dialog uses it.
- **Field** (any other text box in a dialog goes in `kit::boxed`): label above (caption, muted), box 32 high with outline, optional helper line below (caption), or an error line instead of it
  (error colour, with the field outlined in the error colour). Placeholder is a hint, never the label.
- **Switch row**: label, optional description (caption), a 36 x 20 switch on the right; the whole row is the hit area; role CheckBox.
- **Segmented control**: a few options in a raised capsule (it wraps when they are wider than the dialog), the selected one solid `accent` with `on_accent` text.
- **Search field**: field with a leading search icon and a trailing clear button (shown when not empty).
- **Tabs**: underline style: text, the selected tab in `text` colour with a 2 pt accent underline, others `muted`; 36 high.
- **List row**: 44 pt (two lines) or 36 pt (one line); hover fill `strong` 8 percent, selected fill `accent` 18 percent, leading avatar or
  icon, trailing meta or action; the row is one click target, trailing buttons are separate.
- **Section header**: caption-size, strong, muted, `SP_3` above and `SP_1` below.
- **Empty state**: 24 pt icon, one line message, optional action button, centred in the body.
- **Banner**: full width, 6 radius, 14 percent tint of its colour as the fill and a 1 pt stroke of the colour: info, warning, error, success.
- **Menus** (popups, not dialogs): 32 high items, danger items in `error` colour, separators 1 pt with `SP_1` margin, shortcut hints right
  aligned in caption style. Every popup menu and submenu calls `kit::menu` first; lines are `kit::menu_item` / `kit::menu_danger`, groups are split
  by `kit::menu_separator`.
- **Media viewers** (picture, video): `kit::media_close`, the close icon on a dark disc in the top right corner. The YouTube player has no overlay
  (its web view covers everything), so its close button is in the header like a dialog's.
- Toasts and the status line stay in the bottom bar (`self.status`); chips, badges and tooltips are unchanged.

## Accessibility

- Contrast: text 4.5:1, UI components and focus ring 3:1, in both themes (the palette is checked in `a11y.rs`).
- Every control has an accessible name; icon buttons are labelled (`icons::action`), switches report checked state, the dialog title is
  the first label in the tree. Errors are read by screen readers because they are labels inside the dialog.
- Hit areas at least 28 x 28; rows at least 36 high. Nothing depends on hover alone. Colour never carries meaning alone (errors say
  "Could not ...", success says "Saved").
- Keyboard: everything reachable with Tab, Enter or Space activates, arrows move in lists, Esc closes.
- Respect Reduce motion (`motion::dur`).

## Rules for code

- A new dialog uses `Dialog` and the `kit` parts; no `egui::Modal` and no `Frame::new().fill(pal().panel)` in a feature file.
- Modal guards stay state based (`xxx_modal()`); `Dialog` needs no registration.
- A destructive question names its target if that is drawn somewhere, and whatever draws it calls `tether::mark` with the same id. Outside
  `kit::confirm`, a destructive dialog also calls `.destroys()`.
- Geometry tests use the real window (see `docs/dev-screenshots.md`): fixed size, footer inside, close button in the corner.

## Rules found in the web-client pass (docs/design/web-reference.md)

- A destructive confirmation names the object in its title and says what it does in the body, and its title wraps (never cut): "Leave private channel # name?". The destructive button repeats the verb.
- Anything drawn after a scrolling list in a fixed dialog (a banner, a note) is reserved first (`kit::list_height`), so it never runs into the footer.
- A list row reserves its action buttons first and truncates its text in what is left (`kit::list_row` with `RowParts`).
- A search or Find box takes the keyboard focus only when the dialog opens (`kit::focus_if_free`), so Tab can leave it.
- A long host or name in a warning is cut in the middle (`kit::middle`), so its end, the part that identifies it, stays visible.
