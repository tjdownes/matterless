# Parity matrix: left panel, Mattermost web app vs matterless

Companion to `spec.md`; same format as `specs/060-admin-console/parity-matrix.md`. Rule: **parity except plugins and enterprise**.

- **Status**: `have`, `partial`, `missing`, `out` (plugin / enterprise / web-only chrome).
- **Endpoint**: every path here is `docs` (public REST API reference and product knowledge). None was seen in the network log: the walk was strictly read-only and no action was triggered. Paths are relative to `/api/v4`.
- **Perm**: server permission that gates it (Mattermost names). "member" = being in the channel.
- **What was seen** is from the owner's server (Entry edition, one team). Labels only; no names, emails or codes are recorded.
- **Phase**: P1 first, P2, P3. **Bead**: `mtl-yab0.N` = child of epic `mtl-yab0`.

**Total: 89 have, 2 partial, 0 missing, 7 out. Score 98.9% of the 91 rows in scope.**

Score = (have + half of partial) / rows in scope; `built` and `done` count as `have`. `tools/check-docs.sh` recounts it.

## 1. Team rail and team header

| Feature | Where in web | Status in matterless | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|---|
| Team rail (squares, one per team; hidden when only one team, the team name shows in the sidebar header instead) | far left / header | have (rail, order, badges); server-tested | `GET /users/me/teams`, `/users/me/teams/unread` | | | 053 |
| Unread / mention badge per team | rail | have; server-tested | `GET /users/me/teams/unread` | | | 053, visual check `.16` |
| "+" on the rail: Join another team (list of open teams) | rail | have; server-tested | `GET /teams`, `POST /teams/{t}/members` | open teams | | 053 |
| Team name menu (header chevron): Invite people, Team settings, Manage members, Leave team, Create a team, Learn about teams | sidebar header | built in feat/left-panel-teams (header menu, rail right-click; admin entries hidden for non-admins); server-tested | | see rows below | P2 | `.11` |
| Join another team in the menu (web shows it only when open teams exist) | team menu | built (always shown; the list says when none are open); server-tested | `GET /teams` | | P2 | `.11` |
| Rail right-click / hover menu | rail | built (Team settings for admins, Leave team) | | | P2 | `.11` |
| Create a team (name, URL, open invite) | team menu / rail | built in feat/left-panel-teams; server-tested | `POST /teams` | create_team | P2 | `.11` (supersedes mtl-bil) |
| Invite people: To box (name or email), Invite, Copy invite link | team menu, "Invite Members" row, header "+" | have (email, link, and people of the server by name); server-tested | `POST /teams/{t}/invite/email`, `POST /teams/{t}/members/batch`, team `invite_id` | invite_user, add_user_to_team | P2 | `.10` |
| Team settings: Info (name, description max 50, team icon, remove image) | team menu | have; server-tested | `PUT /teams/{t}/patch`, `POST/DELETE /teams/{t}/image` | manage_team | P2 | `.12` |
| Team settings: Access (Public or Private team, allowed email domains, Invite code + Regenerate) | team menu | built in feat/left-panel-teams (open invite, allowed domains, regenerate with confirm); server-tested | `PUT /teams/{t}/patch`, `POST /teams/{t}/regenerate_invite_id` | manage_team | P2 | `.12`; invite code is secret-equivalent |
| Manage members (list, roles, remove) | team menu | built in feat/left-panel-teams (list, search, role toggle, remove); server-tested | `GET /teams/{t}/members`, `PUT /teams/{t}/members/{u}/schemeRoles`, `DELETE ...` | manage_team, manage_roles, remove_user_from_team | P3 | mtl-wbm (narrowed) |
| Leave team (confirm) | team menu | have; server-tested | `DELETE /teams/{t}/members/{me}` | | | 053 |
| Drag to reorder teams | rail | built (drag or Move up / Down; mtl-vvrt); server-tested | `PUT /users/{u}/preferences` (teams_order) | | P3 | `.14` |
| Cmd+1..9 switch team | keyboard | have | | | | 053 |
| Plugin icons in the product menu (Boards, Playbooks, Calls) | grid menu top-left | out | | | | |

## 2. Sidebar header, switcher, top entries

| Feature | Where in web | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|---|
| Header "+" ("Browse or create channels") menu: Create new channel, Browse channels, Open a direct message, Create new user group, Create new category, Invite people | sidebar header | built in feat/left-panel-create (was: missing); Invite people opens its window | | | P2 | `.7` |
| Create new user group | header "+" | out (enterprise: user groups) | | | | |
| "Add Channels" row at the end of Channels | list | built in feat/left-panel-create (was: missing) | | | P2 | `.7` |
| "Invite Members" row at the end of Direct messages | list | partial: no row; **Invite people** is in the "+" and team menus | | | P2 | `.7`, `.10` |
| Find channel box / Jump to (Cmd+K): recent first; channels, DMs, Threads, people | sidebar top | have (people without a DM, max 5; plus a "Create a direct message..." row when nothing matches); server-tested | `POST /users/search`, `GET /teams/{t}/channels/search` | | | spec 023/018 |
| Filter by unread (toggle, Cmd+Shift+U): hides all but unread and the open channel | icon left of Find | built in feat/unread-filter (was: missing; the *Unreads* section already existed) | client side | | P2 | built in feat/unread-filter |
| Threads entry | top of list | have; server-tested | `/users/{u}/teams/{t}/threads` | | | 035, mtl-2no |
| Drafts entry (count) | top of list (appears when drafts exist) | have (Drafts (n) entry unfolds to the channel drafts: open, delete; synced with the server, spec 074; thread drafts not listed, but marked at their message and in the Threads window); server-tested | `GET /users/{u}/teams/{t}/drafts` | | P3 | `.15`, mtl-eie |
| Saved messages / Recent mentions (icons in the top bar) | top bar | have saved / have mentions (Recent mentions entry = search for `@me`); server-tested | `GET /users/{u}/posts/flagged`, `POST /teams/{t}/posts/search` | | P3 | `.15`, mtl-i46 |
| Insights, Playbooks, Boards, Calls | n/a / plugin | out (none shown on this server) | | | | |

## 3. Category headers

Web defaults: **Favorites**, **Channels**, **Direct messages** (plus custom). The "..." button appears on hover; tooltip "<name> category options". Favorites and Channels showed the same menu; Direct messages a different one. Custom categories also have Rename and Delete (from the API/product docs, not seen on this server since it has no custom category).

| Feature | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|
| Fold / unfold by clicking the title (folded still shows unread and the open channel) | have; server-tested | `PUT /users/{u}/teams/{t}/channels/categories/{c}` (`collapsed`) | | | 050 |
| Unread count shown on a folded header | have | | | | 050 |
| Hover "..." button on every header | built in feat/left-panel-rows (was: missing (right-click only, and only in experimental categories mode)) | | | P1 | `.5` |
| Mark category as read | built in feat/left-panel-rows (was: missing) | `POST /channels/members/{me}/view` per unread channel | member | P1 | `.5` |
| Mute / Unmute category | built (title menu; the server mutes the channels, followed live); server-tested | `PUT .../categories/{c}` (`muted`) | | P1 | `.5` (absorbs mtl-r41) |
| Sort: Alphabetically, Recent activity, Manually (check on the active one) | built in feat/left-panel-rows (was: partial (right-click, experimental mode)); server-tested | `PUT .../categories/{c}` (`sorting`) | | P1 | `.5` |
| Sort for Direct messages: Alphabetically, Recent activity (no Manually) | built in feat/left-panel-rows (was: partial) | same | | P1 | `.5` |
| Direct messages "Show": 10, 15, 20, 40 (how many recent DMs) | built in feat/left-panel-rows (was: missing) | `PUT /users/me/preferences` (`sidebar_settings`/`limit_visible_dms_gms`) | | P2 | `.5` |
| Create New Category (name dialog "Name your category", hint "Drag channels into this category", Cancel/Create) | built in feat/left-panel-rows (was: partial (right-click, experimental)); server-tested | `POST .../categories` | | P1 | `.5` |
| Rename category (custom only) | built in feat/left-panel-rows (was: partial); server-tested | `PUT .../categories/{c}` | | P1 | `.5` |
| Delete category (custom only; channels go back home) | built in feat/left-panel-rows (was: partial (confirm exists)); server-tested | `DELETE .../categories/{c}` | | P1 | `.5` |
| "Open a direct message" item in the DM header menu | partial: the "+" on the title, Cmd+Shift+K and "Open a direct message" in the sidebar "+" menu (`.7`) open the window; the menu of the title has no such item | | | P1 | `.2` |
| Hover "+" on the Direct messages header ("Write a direct message", Cmd+Shift+K) | have (tooltip "Create a direct message (Cmd+Shift+K)") | | | P1 | `.2` |
| Drag and drop channels between and inside categories; drag categories | built in feat/sidebar-dnd (was: missing); server-tested | `PUT .../categories`, `PUT .../categories/order` | | P3 | `.14` (mtl-8b1) |
| Server categories on by default | have (a settings file from before says off and keeps it); server-tested | | | P2 | `.16` |
| Default grouping when categories are off keeps working | have; server-tested | | | | 050 |

## 4. Channel row (Channels, Favorites, custom categories)

Hover "..." (tooltip "Channel options") and, in web, no custom right-click menu. Menu seen on a public channel: **Open in new window**, **Mark as Unread**, **Favorite**, **Mute Channel**, **Move to...** (submenu: Favorites, Channels with a tick on the current one, New Category), **Copy Link**, **Add Members**. Leave/Archive are in the channel header menu (see section 6); the row menu for a private channel I created is expected to add Leave (docs).

| Feature | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|
| Right-click menu | have (Favorite, Mute, Notification preferences, Move to, Move up/down) | | | | 029, 044, 050 |
| Hover "..." button | built in feat/left-panel-rows (was: missing) | | | P1 | `.4` |
| Favorite / Unfavorite | have; server-tested | `PUT .../categories` (Favorites) / `PUT /users/me/preferences` | | | 029 |
| Mute / Unmute channel | have; server-tested | `PUT /channels/{c}/members/{u}/notify_props` | member | | 029 |
| Mark as Unread / Mark as read | built in feat/left-panel-rows (was: partial (mark unread on a message; mark read on open)); server-tested | `POST /channels/members/{me}/view`, `POST /users/{u}/posts/{p}/set_unread` | member | P1 | `.4` |
| Move to... incl. New Category | have (while server categories are on; with New Category); server-tested | `PUT .../categories` | | P1 | `.4` |
| Copy Link | built in feat/left-panel-rows (was: missing) | none (builds `<site>/<team>/channels/<name>`) | | P1 | `.4` |
| Add Members | have (row menu opens Details); server-tested | `POST /channels/{c}/members` | manage_*_channel_members | P2 | `.4`, `.8` |
| Notification preferences | have; server-tested | `PUT /channels/{c}/members/{u}/notify_props` | | | 044 |
| Open in new window | out (web-only) | | | | |
| Leave channel (confirm) | built in feat/left-panel-rows (was: partial (top bar only)); server-tested | `DELETE /channels/{c}/members/{u}` | | P1 | `.4` |
| Unread badge, mention count, bold when unread, muted dimmed | have; server-tested | | | | 028 |
| Channel icons (globe public, lock private, archive box) | have | | | | 065 |

## 5. Direct and group message rows

Menu seen on a DM: **Open in new window**, **Mark as Unread**, **Favorite**, **Mute** (note: "Mute", not "Mute Channel"), **Move to...**, **Close Conversation** (red). No Copy Link, no Add Members. The row shows the person's picture with a presence dot, a custom-status emoji after the name, "(you)" for self.

| Feature | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|
| Presence dot, custom status emoji, "(you)" | built in feat/left-panel-rows (was: partial (dot yes; emoji and "(you)" no)); server-tested | `POST /users/status/ids`, custom status in profile | | P3 | `.4` |
| Favorite / Mute / Move to | have / have / have | as above | | | |
| Mark as unread | have (row menu) | | | P1 | `.4` |
| Close Conversation | built in feat/left-panel-rows (was: missing); server-tested | `PUT /users/me/preferences` (`direct_channel_show` / `group_channel_show` false); reopens on new message or opening | | P1 | `.4` |
| View profile (from row) | built in feat/profile-card (was: missing): "View profile" in a direct message row's menu; the card also opens from member lists, pins/search authors and the quick switcher (right-click or Shift+click a person); server-tested | `GET /users/{id}`, `GET /users/{id}/status` | | P1 | `.3` |
| Group message rows (numbered badge) | have; server-tested | | | | 023 |
| Sort Recent activity / Alphabetical; Show N | built in feat/left-panel-rows (was: partial) | | | | `.5` |

## 6. Channel header (reachable from the panel)

| Feature | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|
| Favorite star next to the name | have (top bar); server-tested | | | | 029 |
| Name menu: Open in new window | out | | | | |
| View Info | have (Details); server-tested | `GET /channels/{c}` | | | 032 |
| Mute Channel | have; server-tested | | | | 029 |
| Notification Preferences | have; server-tested | | | | 044 |
| Channel Settings (rename, URL, header, purpose, privacy, archive, bookmarks) | have (Details and the header menu); server-tested | `PUT /channels/{c}/patch`, `PUT /channels/{c}/privacy` | manage_*_channel_properties | P2 | mtl-7c6 |
| Bookmarks Bar submenu | done (channel header menu and the bar; licensed servers); server-tested | `/channels/{c}/bookmarks` | *_bookmark_*_channel | P3 | mtl-1y6 |
| Members (side panel: Channel admins / Members, Manage, Add) | have (Details window, up to 5000; make or remove admin); server-tested | `GET /channels/{c}/members` | | P2 | `.3`, mtl-1b1 |
| Move to... (from the header) | built in feat/left-panel-rows (was: missing); server-tested | | | P2 | `.4` |
| More actions > Enable calls | out (Calls plugin) | | | | |
| Leave Channel / Archive Channel (red) | have; server-tested | `DELETE /channels/{c}/members/{u}`, `DELETE /channels/{c}` | | | 023 |
| Member count button, pinned, files, "Start call" | have (top bar; the call button is out: Calls plugin); server-tested | | | | |

## 7. Dialogs

| Dialog | What was seen | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|---|
| **Direct Messages** (built, `.1`; my own conversation and deactivated people I have one with open at a click; double-click-to-go is not offered) | Search box "Search for people", hint "Use up/down to browse, enter to select. You can add 7 more people.", "6 of 14 members", rows: avatar, @name, full name, status dot, email; labels Deactivated and BOT; recent first; **Go** | have; server-tested | `POST /users/search`, `POST /channels/direct`, `POST /channels/group` | | P1 | `.1` |
| **Create a new channel** | Channel name (floating label), URL preview with Edit, Public (checked) / Private radio cards, "Choose a default category (optional)" with note "sets the default sidebar category for users when they join", Channel Purpose (note "displayed when browsing"), Cancel, Create channel (disabled when empty) | built in feat/left-panel-create (was: partial; the web's "default category" note is not shown); server-tested | `POST /channels` | create_public_channel / create_private_channel | P1 | `.6` |
| **Create New Category** | Name box, hint "Drag channels into this category to organize your sidebar", Cancel/Create | have (while server categories are on); server-tested | `POST .../categories` | | P1 | `.5` |
| **Browse Channels** | Title, "Create New Channel" button, search, "N Results", Channel Type: All / Public / Private / Archived, Hide Archived (default on), Hide Joined, rows: icon, name, Joined tick, member count; **Join** button on hover | built in feat/browse-parity (was: partial); Join is always shown (not only on hover); its requests run against 12.2.1 (docs/testing.md); server-tested | `GET /teams/{t}/channels`, `POST /teams/{t}/channels/search`, `GET /teams/{t}/channels/deleted`, `POST /channels/stats/member_count` | | P2 | `.8` |
| **Find Channels** (Cmd+K) | "Type to find a channel. Use up/down, enter, esc.", Recent list; results mix channels, DMs, Threads | have; server-tested | | | | 018 |
| **Invite people to <team>** | To: "Enter a name or email address", Copy invite link, Invite | have; server-tested | see section 1 | | P2 | `.10` |
| **Team Settings** | left tabs Info and Access (see section 1) | have; server-tested | | manage_team | P2 | `.12` |
| **Create a team** | web page flow: name, then URL, then open-invite choice (not opened; docs) | have; server-tested | `POST /teams` | create_team | P2 | `.11` |
| **Leave team** confirm | | have; server-tested | | | | 053 |

## 8. Profile popover (card)

Seen for another user: role badge (System admin), picture with status dot, "Last online ... ago" line when offline, @username, email (shown because the server allows it), Local Time with offset, Status (custom status emoji + text), **Message** button, **Add to channel** icon, call icon (plugin). Own popover: Edit Profile button, "Set a status" link, DM-to-self icon, no Message.

| Feature | Status | Endpoint(s) | Perm | Phase | Bead |
|---|---|---|---|---|---|
| Open from author / @mention | have | `GET /users/{id}` | | | 034 |
| Open from a sidebar DM row, the member list, the switcher, the DM header picture or name | built (DM header: mtl-yab0.17) | | | P1 | `.3`, `.17` |
| Message (creates or opens the DM) | have; server-tested | `POST /channels/direct` | | | 034 |
| Message myself (own popover) | have (**Message yourself** in Your profile, `(you)` in the Direct Messages window); server-tested | `POST /channels/direct` | | | `.19` |
| Add to channel | have (offered only where my roles allow it) | `POST /channels/{c}/members` | manage_public_channel_members, manage_private_channel_members | P2 | `.3` |
| Local time, custom status, last online, role badge, email (if shown) | have; server-tested | `GET /users/{id}`, `/users/{id}/status` | | P2 | `.3` |
| Mention / Copy @username (matterless extras) | have | | | | 034 |
| Call | out | | | | |

## 9. User status menu (avatar, top right in web; footer in matterless)

Seen: Set custom status; Online (tick), Away, Do not disturb (submenu, "Disables all notifications"), Offline; Profile; Log out. All covered: status menu is in the sidebar footer (spec 021, 051); Away and Offline included. Row status: have. Not part of this epic.

## 10. Keyboard (web names seen or documented; matterless today in brackets)

| Shortcut | Does | Status |
|---|---|---|
| Cmd+K | Find channels | have |
| Cmd+Shift+K | Open the Direct Messages dialog (tooltip on the DM "+") | have |
| Cmd+Shift+L | Browse channels | have |
| Cmd+Shift+U | Filter by unread (tooltip on the filter icon) | built in feat/unread-filter (`.9`; the rest of `.13` is open) |
| Alt+Up / Alt+Down | previous / next channel | have |
| Alt+Shift+Up / Down | previous / next unread channel | have |
| Cmd+Shift+A (settings in older versions), Cmd+Shift+M (recent mentions), Cmd+Shift+E (emoji picker), Cmd+/ (shortcut list) | docs, not verified on this server | have (`mtl-l7d`) |
| Cmd+1..9 | switch team | have |

## 11. Counts and states worth copying

| Behaviour | Our version |
|---|---|
| Tooltips on every icon button, with the key ("Write a direct message", Cmd+Shift+K) | same words in the tooltip |
| Disabled primary button until the form is valid; Cancel never writes | same |
| Menus and submenus open on hover; the current choice carries a tick (Sort, Move to, Channel type) | tick in egui menus |
| Empty lists say why ("No other team you can join") | same tone |
| Dialog hint "You can add N more people" counts down | same |
| Closing a conversation has no confirm | no confirm |
| Deactivated people are listed with a label in the DM dialog | labelled; a click opens the conversation I have with them, no new one |
| Archived channels are marked and filterable, not hidden | same |
| Browse "Hide Archived" on by default, "Hide Joined" off | same |

## 12. Not read, and why

Right-click on a row in web gives the browser's own menu (no custom menu): nothing to copy. The *Create a team* page was not opened (it navigates away), the *Manage members* dialog click missed (a menu closed before the click landed), and the server has no custom category, so Rename/Delete were not seen. Those rows are marked docs-only. Mark-as-read, Mute and Favorite were never clicked.
