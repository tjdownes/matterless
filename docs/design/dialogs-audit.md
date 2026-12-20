# Dialog audit (2026-12-20)

Before-state of every modal in the app, read from the code and from screenshots (dark and light, 1100x760, demo scenes; see
`docs/dev-screenshots.md`). Screenshot names are the scene names (`MATTERLESS_SCREENSHOT_SCENE`): `about`, `confirm`, `archive`,
`leavechan`, `create`, `browse`, `archived`, `details`, `card`, `myprofile`, `status`, `notif`, `search`, `files`, `threads`, `pinned`,
`jointeam`, `leaveteam`, `link`, `catnew`, `settings`, `saved`, `admin`, `switcher`, `picker`, `dm`, `dm2`. The target is
`docs/design/design-system.md`.

## Inventory

| Dialog | Code | Frame width | Padding | Title | Close | Footer buttons (left to right) |
|---|---|---|---|---|---|---|
| Delete message | `main.rs` `show_delete_confirm` | content | 16 | 16 strong | none (Esc) | Cancel, Delete (hard-coded red `0xc0392b`) |
| Leave / archive channel | `channels.rs` `chan_confirm_ui` | 420 | 16 | 16 strong | none | Cancel, Leave/Archive (same hard-coded red) |
| Leave team | `teams.rs` `team_confirm_ui` | 420 | 16 | 16 strong | none | Cancel, Leave team (`badge_bg`) |
| Open link anyway | `linkguard.rs` | max 460 | 16 | 16 strong | none | Cancel, Open anyway (neutral, not warned) |
| Admin confirm | `admin/confirm.rs` (plain `egui::Modal`, no motion) | max 420 | 16 | 16 strong | none | Cancel, verb (`badge_bg`) |
| About | `about.rs` | 460 / 680 | 20 | 24 / 16 strong | none; "Esc closes this window" text | none; "< Back" button in sub view |
| Custom status | `custom_status.rs` | 380 | 20 | 18 strong | none | **Set status, Cancel** (reversed order) |
| Notification preferences | `notifprefs.rs` | 340 | 16 | 16 strong | text "Close" at the left of Save | Close, Save |
| Profile card | `profile.rs` | 320 | 20 | 18 strong | none; "Esc closes this window" | Message (accent), Mention, Copy @username |
| Profile edit | `profile.rs` | 380 | 20 | 18 strong | none; "Esc closes without saving" | Save, then the Esc hint |
| Browse / Create / Archived channels | `channels.rs` | 560 | 12 | none (selectable tab labels) | none; "Esc to close" | none; actions inline in the page |
| Channel details | `details.rs` | 540 | 16 | 16 strong | none; "Esc to close" | per-section Save buttons |
| Direct Messages | `dm.rs` | 480 | 14 | 16 strong | none; "Esc to close" | Go (accent, bottom right) |
| Quick switcher | `main.rs` | 520 | 8 | none (search box) | none; key hint | none |
| Search messages | `main.rs` | 620 | 8 | none (search box) | none; key hint | none |
| Files | `files.rs` | 640 | 12 | 16 strong | none; "Esc to close" | none |
| Threads | `threads.rs` | 620 | 12 | 16 strong; buttons "Mark all read", "Refresh" in the title row | none | none |
| Saved / Pinned | `pins.rs` via `settings::shell_sized` | 1000x760 fixed | 16 | 16 strong | text "Close" pill | none |
| Settings | `settings.rs` `shell` | 720x560 fixed | 16 | 16 strong | text "Close" pill | none (changes apply at once) |
| Admin console | `admin/mod.rs` via `shell` | 720x560 fixed | 16 | 16 strong | text "Close" pill | none |
| Emoji picker | `picker.rs` | content | 14 | none | none | none |
| Join a team | `teams.rs` | 480 | 12 | 16 strong | none; "Esc to close" | Join per row |
| Category name / delete | `categories.rs` | content | (own) | own | none | own |
| Picture viewer, video player, YouTube | `main.rs`, `player.rs`, `youtube.rs` | media | 12 | none | picture: own; YouTube: text "Close" pill | media-specific (out of scope except the close button) |

## Headline findings

1. **Eighteen copies of the same frame.** Every dialog builds `Frame::new().fill(panel).stroke(...).corner_radius(12).inner_margin(...)`
   by hand: four paddings (8, 12, 14, 16, 20), two stroke colours (`border` vs `border_strong`), two radii use (12 everywhere, fine), no shared
   header or footer. `admin/confirm.rs` skips `motion::modal`, so it has no fade or rise (`confirm`, `admin`).
2. **No common close affordance.** Settings, Admin, Saved and Pinned have a text "Close" pill; Notification preferences has a "Close" next to
   Save (it is Cancel in disguise); YouTube has a "Close" pill; the other fifteen have nothing and tell the user "Esc to close" in 12 pt faint
   text (`about`, `card`, `create`, `files`). Mouse-only users have no way out of a confirm dialog except Cancel. Fix: one icon close button
   (28 pt, labelled "Close") in the top right corner of every dialog.
3. **Button order and style are inconsistent.** Confirm dialogs put Cancel first (good); Custom status puts the primary first (`status`);
   Notification preferences puts Close first and Save second; Profile edit has Save left and a hint to the right. Destructive buttons use
   three different reds (hard-coded `0xc0392b`, `badge_bg`, plain). Primary buttons are tiny: they are the stock `egui::Button` with a fill,
   about 22 pt high, below the 28 pt hit area the project wants (`create`, `status`, `notif`, `card`).
4. **Windows resize with content.** Browse, Create and Archived channels are one window but three different heights (`create`, `browse`);
   the window also jumps when a list loads. Channel details runs off the bottom of the window with no scroll: the "Name and type" section
   is cut off (`details`). Settings and the admin console are the only fixed-size windows.
5. **Titles are missing or uneven.** Channels window has tab labels where a title should be; quick switcher and search have a bare text box;
   titles are 16, 18 or 24 pt, all `strong`; subtitles exist only in Notification preferences and Channel details.
6. **Tabs look like pills.** `ui.selectable_value` makes filled green chips with no spacing rule (`create`); the Settings sidebar and the
   admin menu use other selectable styles. There is no underline tab.
7. **Form fields have no common shape.** Placeholder-only labels (`create`, `status`: "What's your status?"), labels left of the box in a grid
   (`myprofile`), a label above (login). No helper text, no inline error placement: errors are an unlabelled coloured line above the buttons,
   in three different colours (`error`, `error_soft`, `error_dialog`).
8. **List rows differ.** Browse, Files, Threads, Saved, DM results and the switcher each draw their own row: heights 32 to 58, hover fill
   only in the DM and switcher lists, separators in Browse/Files/Threads, no selected state in Browse.
9. **Empty and loading states are bare text** ("Loading…", "No channels to join") in faint grey, no icon, no action.
10. **Checkbox and radio rows have no descriptions** (`notif`, `create`); the stock egui checkbox is 14 pt, below the hit area rule.
11. **Dark backdrop is too light.** The dim behind a dialog is 110/255 black on dark, which on a near-black window barely separates the
    dialog from the page (`about` dark: the page text stays fully readable). Light uses 70/255 and works. Fix: dark 150.
12. **Esc and Enter are per dialog.** Esc works everywhere (egui `Modal`). Enter: Custom status saves from the text box, Profile edit saves
    from any field, Delete message never. Notification preferences ignores a backdrop click on purpose (unsaved edits), the others close.
    There is no initial-focus rule: Create focuses the name box, confirm dialogs focus nothing (so Enter does nothing, which is the right
    default for destructive ones, but undocumented).
13. **No accessible dialog role or labelled close.** Titles are plain labels; only the Settings window's tests look at the size.

## What was already good (keep)

- Fixed-size `shell` / `side_pane` / `page_pane` for Settings, Admin, Saved: the geometry test (`the_window_is_the_same_size_in_every_section`)
  and the "never resizes with the text size" rule.
- `motion::modal` (fade and 8 px rise, reduced-motion aware).
- Every dialog is a `Modal`, so keyboard focus stays inside it and Esc closes it.
- The modal guards (`any_modal`, `chan_modal`, ...) are state-based, not drawing-based, so a shared drawing kit needs no registration.
