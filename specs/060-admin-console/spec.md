# Feature Specification: Admin console (administer the server from matterless)

**Feature Branch**: `docs/admin-plan` (planning), then `feat/admin-*` per bead
**Epic bead**: `mtl-b37` (children `mtl-b37.1` to `mtl-b37.24`); non-admin gaps are separate beads (listed at the end)
**Status**: Built: the console shell, the Edition, Statistics, Workspace Optimization, Users, Teams, Channels, Bot Accounts, Server Logs, Permissions with team override schemes, System Roles, webhook, slash command, OAuth app and plugin pages, the server settings pages and the test and maintenance actions; the other pages are placeholders. What each has been run against is in `docs/testing.md` ("Not covered": what needs a paid licence). Companion: `parity-matrix.md` (every feature found, with endpoints).

## Background

The owner wants to do server administration from matterless, as the Mattermost System Console does, and wants parity with the web app for ordinary use too, **except plugins and enterprise-only features**. The plan comes from a read-only walk of the owner's self-hosted server in the web app (edition "Entry", very recent server version) and from the public REST API reference. See `parity-matrix.md` for what was seen and what is from the docs.

What the walk showed that shapes the design:
- The console is organised in 11 sidebar categories (About, Reporting, User Management, System Attributes, Environment, Site Configuration, Authentication, Plugins, Integrations, Compliance, Experimental). Almost all settings are one config object (`GET /config`, one section per page, Save per page). A small set of pages are real data tools: Users, Teams, Channels, Permissions, Statistics, Logs.
- Access is fine-grained: the server has `system_admin`, `system_manager`, `system_user_manager` and `system_read_only_admin` roles, and each console area has a `sysconsole_read_*` and `sysconsole_write_*` permission. A matterless admin tool must follow these, not a single "is admin" flag.
- Many pages are enterprise features that are only upsell pages on this server ("with Mattermost Enterprise", Start trial). They are out of scope.
- The web console shows some secrets in clear (slash command tokens). matterless must not.

## User Scenarios & Testing

### User Story 1 - Open the console and see what I may do (Priority: P1)
**Acceptance Scenarios**:
1. **Given** my roles include any `sysconsole_read_*` permission, **Then** an **Admin console** entry shows (menu or Settings); otherwise it is not shown at all and none of its requests are made.
2. **When** I open it, **Then** a window with a **left-hand menu** of collapsible categories opens; the page area is on the right. Categories I cannot read are hidden; pages I can read but not change are marked read-only and have no Save or action buttons.
3. **When** I switch between pages (or collapse a category), **Then** the screen keeps its layout. (The reported bug in Settings, where switching tabs resizes the window, must not exist here; see FR-002.)
4. **Given** the server turns off a feature (plugin disabled, feature flag off, enterprise page), **Then** the entry is hidden or marked "Not available in matterless" rather than broken.

### User Story 2 - Look: statistics, users, teams, channels, permissions (Priority: P1)
1. Users: search, filter (role, team, active/deactivated), columns, paging; a user page shows profile fields, authentication method, MFA, teams and roles, last login and activity.
2. Teams and Channels: list including archived and private; a page shows settings, access mode, members.
3. System and Team Statistics, Workspace Optimization (the same checks as the web console), Edition and License (view only), Feature Flags (read-only table), and a read-only viewer for every config section.
4. Permission schemes: the system scheme and team overrides, role by role, as a read-only list of permission names with their descriptions.

### User Story 3 - Manage people and spaces (Priority: P1)
1. On a user: Deactivate or Activate, change role, Reset password (send the reset email; or set a temporary password), Remove MFA, Verify email, Revoke sessions, edit name/username/email/position.
2. On a team: archive or restore, switch open/invite-only, change allowed domains, add or remove members, change a member's role.
3. On a channel: archive or restore, convert public/private, add or remove members, change a member's role.
4. Every action asks first with a dialog that names the target and the effect (FR-020).

### User Story 4 - Change server settings (Priority: P2)
1. I open a Site Configuration, Environment or Authentication page, change fields, and press Save; a **diff** (field name, old, new; secrets shown only as "changed") appears with a confirm button naming the server and the section.
2. The server's own validation errors are shown beside the field (the server answers 400 with an id and a message; show the message, cleaned).
3. Fields forced by an environment variable are locked with a note. Settings that need a restart show a banner after Save.
4. Test buttons (Test Live URL, Test Connection for file storage and SMTP) run only after a confirm that says what leaves the server (for example "sends a test email to your address"), and show the server's answer.

### User Story 5 - Integrations, bots, emoji, plugins, logs (Priority: P3)
1. Incoming and outgoing webhooks, slash commands, OAuth apps: list, create, edit, delete, regenerate token. A new token or secret is shown once in a window with a **Copy** button and is never written to disk or log.
2. Bot accounts: create, edit, enable or disable, assign owner, create or revoke a token.
3. Custom emoji: upload (PNG/GIF/JPEG, size limit from the server), delete; everyone can add their own, admins can delete any.
4. Plugins: list, status, enable or disable, remove. (Per-plugin settings are out of scope.)
5. Server Logs viewer with level filter and download; user report export.

### User Story 6 - Everyday gaps (non-admin) (Priority: P1 to P3)
Scheduled messages, team settings/invite/manage members, channel rename and convert, security settings (password, MFA, sessions, tokens), recent mentions, reminders, bookmarks, priority. See the bead list below; each is its own small spec when built.

## Requirements

### Foundation
- **FR-001**: The console is a screen of the main window (spec 075 replaced the dialog), opened from the profile menu or `Cmd+Shift+A` (final key decided with the shortcuts bead `mtl-l7d`). It has a left menu of categories, each collapsible (a chevron, state remembered per category in the settings file; collapsed state is not secret).
- **FR-002**: The console takes the main window's space beside the team rail (spec 075). Page content must never change the window size or run past the page's edge. The fixed-size rule still applies to Settings (bead `mtl-f3y`).
- **FR-003**: Visibility comes from the server. At sign-in and when the console opens, read `GET /users/me` (roles) and `POST /roles/names` for those roles; the set of permission names is kept in memory only. A page is shown if the user has its `sysconsole_read_<area>`; its write controls are shown if it has `sysconsole_write_<area>`. The mapping page to area is a table in code with a test per page.
- **FR-004**: The client's decision is for display only. The server decides; a 403 is shown as "You do not have permission" and the page goes read-only for the session. Also re-read `GET /users/me` and `/roles/names` on any 403 from an admin call (the shell has no admin calls yet, so this is not built); if a refresh fails the last known access stays, which may be stale.
- **FR-005**: One typed request layer for admin calls (new `src/admin/` module tree, `api.rs` stays small). Each call is a small function with its path built through `safe_id`, query parameters bounded, response size capped, and every field optional (server data is hostile: unknown or wrong-typed fields are skipped, never fail a page).
- **FR-006**: No `unsafe`. No new dependency unless it replaces more code than it adds (a JSON diff helper is written by hand; file pickers reuse `rfd`).

### Reading
- **FR-010**: Lists page with the server's paging (`page`, `per_page` at most 200), show "Showing a - b of N" when the server gives a total, and never hold more than a bounded number of rows.
- **FR-011**: Users search uses the server's term search; the term is typed by the admin only. Filters map to documented query parameters. Display names and emails are shown, but are cleaned of control and bidi characters (`text.rs`) and length-capped.
- **FR-012**: Statistics are read with one cheap call first; advanced statistics only on request (as the web console does).
- **FR-013**: The config viewer shows labels and values for every section; any key whose name or value is a masked placeholder, or whose name ends in `Password`, `Secret`, `Salt`, `Key`, `Token`, `DataSource`, `ConnectionString`, `PrivateKey` and similar, is shown as `set` / `not set`, never the value. (The server masks most; do not rely on it.)
- **FR-014**: The Workspace Optimization checks are computed from `GET /config`, `/license/client`, `/system/ping` and statistics; no data leaves the machine except calls to the owner's server. The "update available" link opens the server's URL in the browser through the existing link guard.

### Writing (the safety rules)
- **FR-020**: Every write goes through one `confirm` dialog helper. The dialog names the server, the object ("user *name*", "channel *name* in team *team*", "setting *Section.Key*") and the effect in a sentence ("Deactivating signs them out and they cannot log in"), and its confirm button repeats the verb. Esc and Cancel do nothing. For permanent or mass actions (permanent delete, Revoke All Sessions, regenerate public-link salt, enforce MFA, change of allowed untrusted connections) and for those that give someone administrator rights, the admin must type the object's name or the word shown.
- **FR-021**: Write controls are not drawn when `sysconsole_write_*` (or the specific permission) is missing; if drawn and the server answers 403, show the reason once and hide them.
- **FR-022**: A write is sent once (no automatic retry), on the worker thread, with a visible in-progress state and the server's answer shown (success text or cleaned error). After success, the affected page is re-read from the server (principle II: the server is the source of truth); nothing is applied optimistically.
- **FR-023**: Actions that affect only the owner's own account (deactivate self, remove own admin role) get an extra warning and are refused when they would leave no system admin the client can see.
- **FR-024**: Admin actions are recorded in the local session log as category and object type only (no names, no values) at `info`. Never log request bodies.

### Secrets and hostile data
- **FR-025**: Passwords and tokens: a temporary password for a user is typed into a masked field, sent once, and cleared at once (`zeroize`-style overwrite of the buffer, not kept in `App`). One-time tokens and webhook secrets returned by the server are shown once in a modal with Copy; the buffer is cleared when the modal closes. Neither is stored, nor written to the settings or log files, nor kept in a screenshot-visible list afterwards (lists show "token set", with Regenerate).
- **FR-026**: Server data is hostile: every text shown is capped and cleaned; URLs from config or integrations are shown as text and opened only through the link guard; HTML or markdown from the server is not rendered in admin pages; counts and indexes are bounded; JSON of unexpected shape shows "unreadable" for that row only.
- **FR-027**: Settings that point to files on the server (TLS key file paths) are paths on the server; the client never reads local files for them. Upload buttons (plugin bundle, brand image, emoji) use the system picker, check size and extension before sending, and refuse symlinks like `attach.rs`.

### Config editing (Phase 2)
- **FR-030**: Edit buffers are per section. On Save compute the diff against the last value read; if empty, no request.
- **FR-031**: Send **only the changed keys** with `PUT /config/patch` (documented; keeps unknown and masked fields untouched). If the server lacks it (404), fall back to `GET /config`, change, `PUT /config` and say so in the dialog (full replace is riskier: another admin's change in between is overwritten, so compare `GET` result again just before sending and refuse if a key we did not touch changed).
- **FR-032**: Secret fields are write-only: left empty means "unchanged" (key omitted); typing a value sends it. The diff shows "changed", never the text.
- **FR-033**: Keys listed by `GET /config/environment` are locked. If a patch is refused for such a key, show the server's text.
- **FR-034**: Field validation is the server's. The client only prevents the obviously wrong (non-numeric in a number field, out-of-range for known ranges copied from the web console such as session lengths), and shows server errors next to the field when the error id maps to a key, otherwise above the page.
- **FR-035**: After a successful save re-read `GET /config` and rebuild the page. A "restart needed" banner shows for sections the console flags (Audit Logging and similar); there is no restart action (the server has none via the API).
- **FR-036**: Settings with a security or lock-out risk get a risk note in the dialog: enforcing MFA, disabling email sign-in, lowering maximum login attempts, changing password rules, disabling account creation, changing Site URL, changing the untrusted-connection allowlist, turning on API user deletion.

### Test and maintenance actions
- **FR-040**: `Test Live URL` (`POST /site_url/test`), `Test Connection` for S3 (`POST /file/s3_test`) and SMTP (`POST /email/test`), `Purge All Caches` (`POST /caches/invalidate`), `Reload Configuration From Disk` (`POST /config/reload`), `Recycle Database Connections` (`POST /database/recycle`), `Invalidate pending email invites` (`DELETE /teams/invites/email`), `Regenerate` public link salt (no endpoint of its own: a new 32-character salt written with `PUT /config/patch`, as the web console does; invalidates all links). Each has an effect sentence in its confirm (FR-020). The body for Test Connection is the current form values; secrets in it are not shown in the dialog.

### Integration pages (Phase 3)
- **FR-050**: Listing needs `manage_*` permissions per type; "all users' integrations" needs the `_others` permission. Create forms replicate the web fields (outgoing webhook: Title, Description, Content Type, Channel, Trigger Words one per line, Trigger When, Callback URLs; slash command: Title, Description, Command Trigger Word, Request URL, Request Method, Response Username, Icon, Autocomplete + hint + description) with the server's validation shown. Reserved or built-in command words are rejected by the server; show its text.
- **FR-051**: Bot tokens, webhook tokens and OAuth client secrets follow FR-025.

## Security notes
- Admin actions are destructive or outward. Read-only is the default state of every page; write controls appear only with the right permission.
- No secrets shown or stored: config secrets masked, tokens shown once, nothing written to disk, nothing logged.
- Hostile server data everywhere (FR-026). Long lists are bounded.
- No `unsafe`. No shell-outs. Uploads go through the picker with symlink and size checks.
- Plain `http://` servers are already refused at login; admin calls reuse the same client and certificate rules.
- A matterless session token for a system admin is powerful: the console opens only in the app's window (no local web server, no URL handler) and a deep link `mattermost://` never opens an admin page.
- Cross-check list for the hostile review of each bead: does the control exist without the permission? does a failing call leave the UI in a state that suggests success? does the confirm name the object? is a secret in a log, a diff or a clipboard history we control? can a long name break layout?

## Key entities
Admin session (permission names in memory), Page (id, area, title, read perm, write perm, loader), Edit buffer (section, changed keys), Confirmation (verb, object, effect, type-to-confirm word).

## Phasing and beads

Order is enforced with `bd dep`. Each bead is sized for one subagent session.

| Phase | Bead | Title (short) | Depends on |
|---|---|---|---|
| 1 | mtl-b37.1 (A1) | Console shell, left collapsible menu, fixed size, permission gating, confirm helper | none |
| 1 | mtl-b37.2 (A2) | About/Edition, System and Team Statistics (built, read-only: `GET /license/client`, `/config/client`, `/system/ping`, `/analytics/old?name=standard\|extra_counts`, `/teams/{id}/stats`; analytics needs `get_analytics`, checked in the server source; TO CHECK on a real server: which admin roles have it and what a sanitised license contains). Charts and user lists: mtl-b37.24. Workspace Optimization: mtl-b37.23 | A1 |
| 1 | mtl-b37.3 (A9) | Read-only config viewer, Feature Flags, env locks, masked secrets (built: All Settings and Feature Flags pages; `GET /config`, `/config/environment`) | A1 |
| 1 | mtl-b37.4 (A3) | Users list and detail (built, read-only: `GET /users` page/per_page 50/role/active/inactive, `POST /users/search` limit 100, `GET /users/{id}` and `/teams`; no team filter yet; TO CHECK on a real server: whether `last_activity_at` is filled in list answers, whether emails are blank for read-only and user-manager admins, and the per_page and search limit caps) | A1 |
| 1 | mtl-b37.5 (A4) | User actions (built: `PUT /users/{id}/active`, `/roles`, `/password`, `/mfa`, `/patch`; `POST /users/password/reset/send`, `/users/{id}/email/verify/member`, `/users/{id}/sessions/revoke/all`; own account never acted on (stricter than FR-023); the user is re-read and compared before each write; no FR-024 log line since the app has no session log; TO CHECK on a real server: all of the writes) | A3 |
| 1 | mtl-b37.6 (A5) | Teams list/detail (built: `GET /teams` page/per_page 50/include_total_count, `POST /teams/search` page+per_page, `GET /teams/{id}` and `/stats`; no archived filter since the server has none; invite id never read; a partial list permission (only public or only private teams) gives a partial list; a paged search from such an account gets 501 and is retried unpaged; TO CHECK on a real server: that a paged search answers `{teams, total_count}`, and whether archived teams appear in the list). Actions built (`src/admin/spaces.rs`): `DELETE /teams/{id}` (never permanent), `POST .../restore`, `PUT .../privacy` (`O`/`I`), `PUT .../patch` (`allowed_domains`), `GET/POST/DELETE .../members`, `PUT .../members/{u}/schemeRoles`, `GET /users/username/{name}`, `POST /users/ids`; TO CHECK on a real server: all of the writes, and which admin roles may read members | A1 |
| 1 | mtl-b37.7 (A6) | Channels list/detail (from the server source: `deleted` returns archived only, `include_deleted` both; with neither `public` nor `private` the list has open and private channels, no DMs or GMs; no `per_page` cap; search matches name, display name and purpose; team names are always included. These settle the matching TO CHECK items below. built: `POST /channels/search` with term, page, per_page 50, public/private, include_deleted or deleted, answers `{channels, total_count}` with `team_display_name`; `GET /channels/{id}/stats` `member_count` in the detail only; no `GET /channels`, and opening a channel reads no `GET /channels/{id}` (a search row is the whole channel). Verified in the Mattermost source: the search handler's permission (any of the sysconsole read channels, groups-write or data-retention-read permissions, else 403), the `ChannelSearch` json tags, `ChannelsWithCount`, `ChannelWithTeamData` tags, that `page` and `per_page` together give `{channels, total_count}`, that the app layer has no 501 path and no per_page cap; stats need `read_channel` on the channel. TO CHECK on a real server: that `deleted` lists only archived channels and `include_deleted` both, that neither `public` nor `private` means all types (and DMs are excluded), the store's per_page cap, whether a read-only admin may read stats and private channels' counts (the count then says no permission), and that search results carry `team_display_name`). Actions built (`src/admin/spaces.rs`): `DELETE /channels/{id}` (never permanent), `POST .../restore`, `PUT .../privacy` (`O`/`P`), `GET/POST/DELETE .../members`, `PUT .../members/{u}/schemeRoles`, and `GET /channels/{id}` to re-check before a write; TO CHECK on a real server: all of the writes, and which admin roles may read a private channel | A1 |
| 1 | mtl-b37.8 (A7) | Permission schemes viewer | A1 |
| 2 | mtl-b37.9 (B1) | Config edit engine (built, with the pages of B2, B3, B4 and the settings of C3, C4 as one table: `PUT /config/patch` of changed keys only, plus the non-pointer strings `RateLimitSettings.VaryByHeader` and `ClientRequirements.*`, which the server's merge would otherwise empty; server errors are shown above the page, not beside a field; no `PUT /config` fallback; TO CHECK on a real server: all of it) | A9 |
| 2 | mtl-b37.10 (B2) | Site Configuration pages | B1 |
| 2 | mtl-b37.11 (B3) | Environment pages | B1 |
| 2 | mtl-b37.12 (B3b) | Environment test and maintenance actions | B3 |
| 2 | mtl-b37.13 (B4) | Authentication pages (non-enterprise) | B1 |
| 2 | mtl-b37.14 (B5) | Permission scheme editor, channel moderation edit | A7 |
| 2 | mtl-b37.31, mtl-b37.32 | Team override schemes (create, edit, delete, teams); Reset to defaults, bookmark and custom-group permissions | B5 |
| 2 | mtl-b37.15 (B6) | Create user, Experimental Features, Developer allowlist | A4 |
| 3 | mtl-b37.16 (C1) | Incoming and outgoing webhooks (built: per team list, create, edit, delete; outgoing token regenerate; an incoming webhook has no token to regenerate. Secrets are masked in the open item with Show and Copy, and can be shown again, since the server gives them again: looser than FR-025. TO CHECK on a real server: all of it) | A1 |
| 3 | mtl-b37.17 (C2) | Slash commands management (built, as C1; TO CHECK on a real server: all of it) | A1 |
| 3 | mtl-b37.18 (C3) | OAuth apps and Integration Management settings | A1, B1 |
| 3 | mtl-b37.19 (C4) | Bot accounts and bot/GIF/CORS/Embedding settings | A1, B1 |
| 3 | mtl-b37.20 (C5) | Custom emoji management | A1 |
| 3 | mtl-b37.21 (C6) | Plugin management (enable/disable/remove) | A1 |
| 3 | mtl-b37.22 (C7) | Server Logs, user report export | A1 |
| 3 | mtl-b37.23 | Workspace Optimization checks | A9 |
| 3 | mtl-b37.24 | Statistics charts, team recent and new user lists | A2 |
| non-admin | mtl-9zd | Scheduled messages | none |
| non-admin | mtl-7c6 | Channel management gaps: rename, convert, GM convert, unarchive, channel roles | none |
| non-admin | mtl-wbm | Team settings, Invite people, Manage members | none |
| non-admin | mtl-9t9 | Profile Security: password, MFA, sessions, tokens, email | none |
| non-admin | mtl-i46 | Recent mentions | none |
| non-admin | mtl-1xm | Post reminders and Forward | none |
| non-admin | mtl-1y6 | Channel bookmarks | none |
| non-admin | mtl-h3d | Message priority, persistent notifications, acknowledgements | none |
| non-admin | mtl-wpw | Custom emoji: upload and delete my own | none (related mtl-dua) |
| non-admin | mtl-gwq | Drafts list view and server sync; Threads parity check | none (related mtl-eie, mtl-2no) |
| settings | mtl-f3y | Settings window: left menu, fixed size (no resize on tab switch) | none |
| later | none yet | Enterprise areas listed in `parity-matrix.md` section 4 | decide per owner request |

## Out of scope
Plugins (Calls, Boards, Playbooks, Copilot, GitHub, Matterpoll, Antivirus, Apps, Channel Export, Dice Roller) and all per-plugin settings; enterprise areas (AD/LDAP and groups, SAML, Guest Access, Data Retention, Compliance Export, Custom Terms of Service, High Availability, Elasticsearch, Attribute-Based Access and System Attributes, Classification Markings, Data Spillage, Burn-on-read, Mobile Security/Intune, Auto-Translation, AI Recaps, Message Export); license upload or trial start; billing; restarting or upgrading the server; editing someone else's personal settings.

## Open questions for the owner
1. Should the console be a window like Settings (assumed), or a full-screen mode of the main window?
2. Reset password: only "send reset email", or also "set a temporary password" (needs a password typed in matterless)? Plan assumes both, with the typed one gated behind an extra confirm.
3. Enterprise pages the server shows: hide them, or show greyed "Not available in matterless"? Plan assumes show greyed with a link to open the page in the browser.
4. Permanent delete of users, teams, channels: leave out entirely (plan) or include behind type-the-name confirmation later?
5. Should the admin console be available when signed in with a personal access token that lacks admin scope? Plan: yes, shown only if the permission checks pass; the server will refuse the rest.

## Verification
Pure logic (permission to page mapping, diff, secret-key detection, text cleaning, confirm wording) gets unit tests. Pages are checked by eye against a real test server (never the owner's production server for writes); each bead's PR notes record what was checked. Do not run write actions against the owner's production server during development.
