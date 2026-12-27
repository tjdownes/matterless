# Web client reference pass (2026-12-20)

Read-only look at the Mattermost web client (dark theme, desktop width) to keep our dialogs familiar. Only layout and behaviour are
recorded: no names, e-mail addresses or ids, and nothing here is copied from its CSS or assets. Captured: Direct Messages, Create channel,
the channel menu, the new-item menus, Settings, Find Channels (quick switcher) and the Leave channel confirmation. Not captured in this
pass (the controls were not reached or were left alone to stay read-only): Notification preferences, profile popover and edit, custom status,
team dialogs, About, Keyboard shortcuts, message priority popover, search, Saved/Pinned, Threads, emoji picker. For those the decision is
"keep ours, which follow the design system".

| Dialog | What the web does | What we do | Decision |
|---|---|---|---|
| Direct Messages | About 525 wide, 20 pt semibold title, **x** at the right. Search box and a blue **Go** on one row, a hint line ("Use up and down to browse, Enter to select. You can add N more people.") with a right-aligned count ("6 of 14 members"). Rows are 60 pt: avatar with presence, `@name`, e-mail underneath. No footer. | 560 wide, title with caption "N of 8 people picked", search field with clear button, chips for the picked people, **Go** in the footer, 40 pt rows. | Keep ours: the footer is where every other dialog puts its main action. Adopted: the count in the header. Improve later: show the e-mail line (needs the server to send it). |
| Create channel | 525 wide, floating-label name field with focus ring, a URL line with an **Edit** link, a Public / Private pair of cards, a default-category select, a purpose box with helper text, footer **Cancel** (text button) and **Create channel** (disabled until a name). | Tabbed Browse / Create / Archived in one fixed window; name field, helper "Web name: ...", purpose, a Private switch, footer Create. | Keep ours: one fixed window for three tasks is calmer. Improve later: a default-category select. |
| Browse channels | Own large modal with filters. | Tab of the Channels window: search, rows with Join, empty state. | Keep ours. |
| Channel menu | Open in new window, View info, Mute, Notification preferences, Channel settings, Bookmarks, Members, Move to, More actions; **Leave** and **Archive** last, in red. | Sidebar row menu and channel header icon buttons (not dialogs). | Keep ours; menus use `kit::menu` (mtl-i6wm.1). |
| New-item menu (+ by the team name) | Create channel, Browse channels, Open a direct message, Create user group, Create category, Invite people (with a one-line description). | Sidebar title menus. | Out of scope here. |
| Settings | About 720 x 710 modal, title, **x**; left list with icons (Notifications, Display, Sidebar, Advanced, plugin preferences); right pane with the section title and a read-only summary per setting, each with an **Edit** link that opens the control inline. | 720 x 560 fixed, left list, right page with the controls shown directly. | Keep ours: fewer clicks, no Edit step. Adopted: the same left-list and right-page shape. |
| Find Channels (quick switcher) | Title "Find Channels", an instruction line, a search box, a RECENT heading, rows with icon, name and handle. | Was "Jump to". | Adopted: title "Find channels" with the instruction as caption. |
| Leave channel confirmation | About 520 wide; a wrapping title with the object ("Leave Private Channel name"); body names the channel in bold and says what follows; footer **Cancel** as a text button and a red "Yes, leave channel". | Title wraps and names the object ("Leave private channel # name?"), body explains, footer Cancel then a red **Leave channel**. | Adopted: wrapping title with kind and name. Kept: our button says the verb without "Yes". |
| Everything | Close **x** top right, Esc closes, backdrop click closes, primary button last and right, destructive buttons red. | Same. | Already matched. |

Where we aim to be better: a single frame and spacing scale for every dialog, fixed sizes that never jump between tabs, footers that stay in
view in a small window, keyboard focus that Tab can leave, and typed-name confirmations that cannot be bypassed by invisible characters.
