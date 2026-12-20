# Feature Specification: Left panel parity with the Mattermost web app

**Feature Branch**: `feat/left-panel-*` (epic bead `mtl-yab0`, children `mtl-yab0.1` to `.16`)
**Status**: In progress: `.6` Create channel and `.7` header "+" menu / Add Channels row are built (branch `feat/left-panel-create`; Invite people is shown off until `.10`, no Invite Members row yet), `.4` row menus and `.5` section menus are built (branch `feat/left-panel-rows`; Mark as unread works for any row, Move to > New category only opens the new-category dialog, Sort > Manually and Rename/Delete stay categories-mode only), `.1` Direct Messages window and `.2` its entry points are built (branch `feat/left-panel-dm`), `.3` profile card is partial (opens from the channel Details member list; local time, last seen, Add to channel and the DM header entry are open beads). Rule from the owner: parity except plugins and enterprise.

**Status**: In progress: `.4` row menus and `.5` section menus are built (branch `feat/left-panel-rows`; Mark as unread works for any row, Move to > New category only opens the new-category dialog, Sort > Manually and Rename/Delete stay categories-mode only), `.1` Direct Messages window and `.2` its entry points are built (branch `feat/left-panel-dm`), `.10` Invite, `.11` Create a team and the team menu, `.12` Team settings and mtl-wbm Manage members are built (branch `feat/left-panel-teams`; no team icon upload), `.3` profile card is partial (opens from the channel Details member list; local time, last seen, Add to channel and the DM header entry are open beads). Rule from the owner: parity except plugins and enterprise.
**Verified read-only in the owner's web client (2026-12-21)**: team menu order and entries (Invite people with "Add or invite people to the team", Team settings, Manage members, Leave team, Create a team, Learn about teams; Join another team shown only when open teams exist); Invite dialog title "Invite people to {team}", box "To:" with hint "Enter a name or email address", Copy invite link, Invite; Team Settings tabs Info (Team Name, Description max 50, Team Icon with Remove image) and Access (Public Team / Private Team discoverability, "Allow only users with a specific email domain to join this team", Invite Code with Regenerate; switching public to private regenerates the code). Not verified: the exact invite link text (the clipboard could not be read; `{site}/signup_user_complete/?id={invite_id}` is Mattermost's standard form), the Create team page, and Manage members. `self.server` is the site root (the API prefix is added per request).
**Source**: a read-only walk of the owner's own Mattermost web app (Entry edition, dark theme, one team, 4 sidebar categories) on 2026-12-20: menus, dialogs and popovers were opened and read, nothing was clicked that changes data. Matrix: `parity-matrix.md` (every row has a status, endpoint, permission, phase and bead).

## What the owner reported
No way to start a direct message with someone from their profile card or from the left panel; channel functions missing (new channel, mark a category as read, ...); user-row functions missing (favorites); team functions missing (add a team).

## What the walk found (and a correction)
- The profile card **already has a Message button** (`profile.rs`), but the card can only be opened from an `@mention` or a message author. It cannot be reached from a sidebar DM row, the member list, or the switcher, so in practice it feels missing. The jump window (Cmd+K) already offers "people without a DM yet" (up to 5).
- The only way to make a DM-less conversation from the sidebar is the group tab of Browse channels, which needs 2 to 7 people: **one person cannot be chosen there**.
- Sidebar rows have only a right-click menu (Favorite, Mute, Notification preferences, and in categories mode Move to / Move up / Move down). Web has a hover "..." button with Mark as read/unread, Favorite, Mute, Move to, Copy link, Add members, Close conversation, Leave.
- Category menus (hover "..." on the title): web has Mark category as read, Mute, Sort, Create new category (and Rename/Delete for custom ones; Show 10/15/20/40 for Direct messages). Matterless has right-click sort/new/rename/delete only in **experimental** categories mode, none in the default grouping, and no mark-read or mute.
- Team header menu in web: Invite people, Team settings, Manage members, Leave team, Create a team, (Join another team when open teams exist), Learn about teams. Matterless has Join (+ on the rail) and Leave (right-click) only.
- Sidebar header "+" menu in web: Create new channel, Browse channels, Open a direct message, Create new user group (enterprise), Create new category, Invite people. Plus "Add Channels" and "Invite Members" rows in the list.
- There is also a "Filter by unread" toggle (Cmd+Shift+U), a Drafts entry and a Threads entry above the lists.

## User Stories (prioritised)

### US1 - Start a direct message (P1)
1. **Given** I click **+** on *Direct messages*, use the header menu's *Open a direct message*, or press Cmd/Ctrl+Shift+K, **Then** a *Direct Messages* window opens: search box (focused), recent conversations first, "You can add N more people", a member count, **Go**.
2. Picking one person and **Go** opens (or creates) the DM; picking 2 to 7 opens (or finds) the group message. Deactivated people are labelled and not selectable (web shows them dimmed with a label; creating a DM with them is refused by the server anyway); bots are labelled.
3. From the profile card **Message** works for anyone; the card opens from an `@mention`, an author, a DM row (*View profile*), a member in the channel members list, and a person in the jump window. The card also shows local time, custom status, last online, role badge, and **Add to channel** when I may add members.
4. **Esc** closes; a failed create says why in the window and changes nothing.

### US2 - Favorites, mute and more for every row (P1)
Hover "..." button and right-click on any channel, DM or group row give the same menu: Mark as read / unread, Favorite / Unfavorite, Mute / Unmute, Move to... (categories, New category), Copy link (channels), Add members (channels; hidden without permission), Notification preferences, Close conversation (DM, group), Leave channel (confirm naming the channel). Favorite and Mute are server-side already (spec 029); this unifies the entry points and adds the rest.

### US3 - Create channel (P1)
**Create a new channel** (header menu, Browse window button, Add Channels row): name (64), URL shown and editable (lowercase letters, digits, hyphen; checked like the server), Public or Private, optional default category, purpose (250). Create is disabled until valid; errors from the server (name taken, reserved) show in the window. The options needing a missing permission are hidden.

### US4 - Category menus (P1)
Hover "..." on every title (also in the default grouping): **Mark category as read**, **Mute / Unmute category**, **Sort** (Alphabetically, Recent activity, Manually; Direct messages offers the first two), **Create new category**, and for custom categories **Rename** and **Delete** (confirm names the category and says channels go back home). Direct messages also has **Show** 10 / 15 / 20 / 40. Mark read asks nothing (it is reversible by "mark as unread") but is bounded (at most 200 channels per click) and reports a count.

### US5 - Teams (P1/P2)
**Create a team** (name, URL, open invite), **Invite people** (email or name, copy invite link), **Team settings** (Info: name, description up to 50, icon; Access: open or private team, allowed email domains, regenerate invite code with a confirm), **Leave team** (exists), **Manage members** (mtl-wbm), the same menu on the team name and as the rail right-click, **Join another team** shown only when there are open teams.

### US6 - Everything else (P2/P3)
Header "+" menu and list rows; Browse channels parity (type filter, hide archived/joined, counts); unread filter; drag and drop (channels, categories, teams); keyboard shortcuts; Drafts and Recent mentions entries; making categories the default.

## Requirements
- **FR-001**: Every write is a worker command with a pure builder in its module and unit tests (shape of the body, path ids through `safe_id`, bounds).
- **FR-002**: Menus show only what the user may do. Permissions come from the member/role data already fetched (`channel_admin`, `team_admin`, system roles via `GET /roles/names`) and, when unknown, the item is shown and the server's refusal is displayed (cleaned). No item for enterprise-only features.
- **FR-003**: Names and text from the server (display names, purposes, team names, deactivated flags) go through `clean_to` / `de_name`; at most 200 people listed, 7 selected, 64-char names, bounded lists.
- **FR-004**: Confirmations name what changes: "Leave # name?", "Delete category X? Its channels move back to Channels", "Leave team X", "Regenerate the invite code? The old link stops working". Close conversation needs none (it is undone by opening the DM again, as in the web app).
- **FR-005**: Optimistic UI follows the categories engine (one write at a time, refetch after the last, an older fetch never undoes a write in flight). Failures leave the old state and say why.
- **FR-006**: All dialogs count as modals for every keyboard guard (`chan_modal`), Esc closes, focus lands in the first field, and they have a screen reader name (spec 055).
- **FR-007**: Transitions: menus and dialogs use the motion helper from mtl-9y9 when it exists; nothing blocks on it.
- **FR-008**: Docs move with the code: README, `docs/help.md` (Sidebar, Channels, Teams, Keyboard shortcuts), CHANGELOG.

## Security notes
- **No secrets**: the team invite code / invite id is a secret-equivalent link token. Never log it, never print it in errors, show it only in the Copy-link / Access view on demand, and never put it in the status line. "Copy invite link" copies to the clipboard only.
- **Server data is hostile**: names, purposes, header text, team descriptions and user lists are cleaned and capped before they are drawn; ids are validated; a user list answer is capped at 200; URL names are validated client side before being sent and again by the server.
- **Invite by email** sends real email from the server: the window shows the addresses it will send to; addresses are trimmed and validated; at most 20 per submit; nothing is sent on Enter in the To box without a visible button press.
- **DM create** never sends the same id twice, never includes my own id twice, and refuses an id that is not a 26-char Mattermost id.
- **Mark category as read** and **Close conversation** write account state: both are bounded, ordered through the categories queue, and reported.
- **Team settings** write to the server for everyone: the Access tab states "Switching a team to private invalidates its invite link".
- No password, MFA code or token is entered anywhere in this feature.

## Known parity gaps
- A direct message with yourself (web offers it from your own card): not offered; the Direct Messages window never lists you.

## Out of scope
- Plugin and enterprise: **Calls** (Start call / Enable calls), **Boards**, **Playbooks**, **Copilot**, user groups ("Create new user group", enterprise), **Guest accounts**, channel/team **policies**. Insights/Playbooks/Boards are not present on the walked server at all.
- Web-only chrome: "Open in new window" (desktop windows can come later), "Learn about teams" (a link; may be added as a plain link), notification permission banner.
- Cross-team **Manage members** with roles stays in `mtl-wbm`.

## Beads
Epic `mtl-yab0`. Children, in dependency order: `.1` DM dialog, `.2` DM entry points, `.3` card everywhere, `.4` row menus, `.5` category menus, `.6` create channel, `.7` header menu and rows, `.8` browse parity, `.9` unread filter, `.10` invite, `.11` create team and team menu, `.12` team settings, `.13` shortcuts, `.14` drag and drop (implemented by existing `mtl-8b1`), `.15` drafts and mentions entries, `.16` categories default and visual pass.
Reconciled with existing beads: `mtl-r41` (mute category) reparented, done inside `.5`; `mtl-8b1` reparented; `mtl-bil` (create team, invite) superseded by `.10` and `.11`, only "join with invite link" stays; `mtl-wbm` narrowed to Manage members; `mtl-u63` and `mtl-emr` merged into `.16`; `mtl-i46`, `mtl-eie` linked from `.15`; `mtl-b20` stays the older categories bead; `mtl-bvu` (status) is only referenced: the status menu already exists in the sidebar footer.
