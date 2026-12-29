# Parity matrix: Mattermost web app vs matterless

Companion to `spec.md`. Rule from the owner: **parity except plugins and enterprise**.

- **Status**: `have` (built, per `src/` and the closed beads), `partial`, `missing`, `out` (plugin or enterprise-only).
- **Source of the endpoint**: `obs` = seen in the browser's network log on the owner's server (read-only walk, Mattermost "Entry" edition, a very recent server version); `docs` = from the public REST API reference / product knowledge, not seen being called. Paths are relative to `/api/v4`.
- **Perm** = the server permission that gates it. System Console areas use `sysconsole_read_<area>` (view) and `sysconsole_write_<area>` (change). The roles `/roles/name/...` returned these counts (so the server really has a fine-grained admin model): `system_admin` 295 permissions, `system_manager` 128, `system_read_only_admin` 71, `system_user_manager` 40, `system_user` 14, `team_admin` 41, `team_user` 16, `channel_admin` 26, `channel_user` 28, `system_guest` 2.
- No personal data, secrets or license details are recorded here: only feature and field names.
- Bead column: existing bead id, or the new one made by this plan (`mtl-...`, filled in the "Beads" section of `spec.md`).

**Total: 105 have, 17 partial, 3 missing, 21 out. Score 90.8% of the 125 rows in scope.**

Score = (have + half of partial) / rows in scope, over sections 1 and 2; `built` counts as `have`. `tools/check-docs.sh` recounts it.

## 1. Non-admin: messaging surface

| Feature | Status | Endpoint(s) | Perm | Notes / bead |
|---|---|---|---|---|
| Login, MFA, token login, SSO via token | have; server-tested | `POST /users/login`, `GET /users/me` | none | 005, mtl-9nx |
| Channels list, unread, mark read/unread | have; server-tested | `/users/me/teams/{t}/channels`, `/channels/members/me/view` | member | spec 004/052 |
| Post, edit, delete own post | have; server-tested | `POST /posts`, `PUT /posts/{id}/patch`, `DELETE /posts/{id}` | create_post / edit_post | 012 |
| Reactions | have; server-tested | `POST /reactions`, `DELETE /users/{u}/posts/{p}/reactions/{e}` | add_reaction | 013 |
| Threads panel (reply thread) | have; server-tested | `/posts/{id}/thread` | read | 002 |
| Collapsed reply threads, Threads view, follow | have; server-tested | `/users/{u}/teams/{t}/threads`, `.../following` | read | spec 035 |
| Search (words, from:, in:, on:, before:, after:) | have; server-tested | `POST /teams/{t}/posts/search` | read | 047 |
| File search | have; server-tested | `POST /teams/{t}/files/search` | read | 054; mtl-tmu |
| Markdown, emoji, code blocks | have | | | 007, 048; mtl-5o6 (syntax highlight) |
| Attachments, images, video preview | have; server-tested | `/files/{id}`, `/files/{id}/preview` | read | 010, mtl-w4k (video, in progress) |
| Send files (attach, drop, paste) | have; server-tested | `POST /files` | upload_file | 016, 058 |
| Custom emoji display (chips, picker, message text) | have; server-tested | `GET /emoji`, `/emoji/{id}/image` | none | 037 |
| Autocomplete @user ~channel :emoji: /command | have; server-tested | `/users/autocomplete`, `/channels/search`, `/commands` | read | 057 |
| Slash commands (built-in + server) | have; server-tested | `POST /commands/execute` | use_slash_commands | 033 |
| Typing indicators, presence dots | have; server-tested | WebSocket `typing`, `POST /users/status/ids` | | mtl-a6w, mtl-ywo |
| Set own status (online/away/DND/offline) | have; server-tested | `PUT /users/{u}/status` | | 021, 051 |
| Custom status (emoji, text, expiry) | have; server-tested | `PUT /users/me/status/custom`, `DELETE` | | 051 |
| Profile popover, own profile (name, picture, position) | partial; server-tested | `GET /users/{id}`, `PUT /users/{id}/patch`, `POST /users/{id}/image` | | 034; mtl-d0x open |
| Profile > Security: change password | have; server-tested | `PUT /users/me/password` |  | mtl-9t9 |
| Profile > Security: MFA setup/remove | have; server-tested | `POST /users/me/mfa/generate`, `PUT /users/me/mfa` |  | mtl-9t9 |
| Profile > Security: sessions list/revoke | have; server-tested | `GET /users/me/sessions`, `POST /users/me/sessions/revoke` |  | mtl-9t9 |
| Profile > Security: personal access tokens (create/list/revoke/disable) | have; server-tested | `GET`/`POST /users/me/tokens`, `POST /users/tokens/revoke\|disable\|enable` | create_user_access_token | mtl-9t9 |
| Change email | have; server-tested | `PUT /users/me/patch` (with password) | | mtl-9t9 |
| Notification settings (global + per channel) | have; server-tested | `PUT /users/{id}/patch` (notify_props), `PUT /channels/{c}/members/{u}/notify_props` | | 044 |
| Display settings (theme, clock, timezone, density) | have; server-tested | `PUT /users/me/preferences` | | mtl-8fg; mtl-3ad open |
| Sidebar categories, favorites, mute, reorder | partial; server-tested | `/users/{u}/teams/{t}/channels/categories` | | 050; drag and drop is built (mtl-8b1); the server's categories are off by default |
| Pinned messages | have; server-tested | `GET /channels/{c}/pinned`, `POST /posts/{id}/pin` | | 025, follow-up mtl-2u7 |
| Saved (flagged) messages | have; server-tested | `GET /users/{u}/posts/flagged` | | 025 |
| Recent mentions | have; server-tested | `POST /teams/{t}/posts/search` with `@me` terms | | 069, mtl-i46 |
| Drafts (persisted, synced) | partial; server-tested | `/users/{u}/drafts`, `PUT /teams/{t}/drafts` | | 049; list and server sync are built, with priority and files; a draft of files alone is not synced (the server keeps none without text) |
| Scheduled messages | have; server-tested | `POST /posts/schedule`, `GET /posts/scheduled/team/{t}`, `PUT/DELETE /posts/schedule/{id}` | | `mtl-9zd`; weekly repeat `mtl-1dl1` |
| Post reminders ("Remind") | have; server-tested | `POST /users/{u}/posts/{p}/reminder` | | mtl-1xm |
| Forward a message | have; server-tested | `POST /posts` with permalink | | mtl-1xm |
| Message priority + persistent notifications + acknowledgement | have; server-tested | `POST /posts` metadata.priority, `POST /users/{u}/posts/{p}/ack` | | `src/priority.rs`; mtl-h3d |
| Burn-on-read messages | out | | | enterprise advanced |
| Channel bookmarks | done (mtl-1y6; licensed servers); server-tested | `/channels/{c}/bookmarks` | | mtl-1y6 |
| Browse channels (public) | have; server-tested | `/teams/{t}/channels` | | mtl-3pp; >1000 channels mtl-3pp.4 |
| Browse archived channels, unarchive | have; server-tested | `GET /teams/{t}/channels/deleted`, `POST /channels/{c}/restore` | manage channel (public/private) | mtl-3pp.2 |
| Create channel, join, leave, archive | have; server-tested | `POST /channels`, `/channels/{c}/members`, `DELETE /channels/{c}` | create_public/private_channel, delete_* | 023 |
| Create group message / DM | have; server-tested | `POST /channels/group`, `/channels/direct` | | 023 |
| Convert GM to private channel | have; server-tested | `POST /channels/{c}/convert_to_channel?team_id=` | | 061, mtl-7c6 |
| Convert channel public <-> private | have; server-tested | `PUT /channels/{c}/privacy` | convert_public_channel_to_private / convert_private_channel_to_public | 061, mtl-7c6 |
| Rename channel (name, URL) | have; server-tested | `PUT /channels/{c}/patch` | manage_*_channel_properties | 061, mtl-7c6 |
| Channel details, header, purpose, members, add/remove | have; server-tested | `/channels/{c}/members`, `PUT /channels/{c}/patch` | manage_*_channel_members | 032 / mtl-1b1 |
| Channel member roles (make channel admin) | have; server-tested | `PUT /channels/{c}/members/{u}/schemeRoles` | manage_channel_roles | 061, mtl-7c6 |
| Channel notification preferences | have; server-tested | `PUT /channels/{c}/members/{u}/notify_props` | | 044 |
| Team menu: Invite people (email, invite link) | have: email, link, and people of the server by name; server-tested | `POST /teams/{t}/invite/email`, `POST /teams/{t}/members/batch`, `POST /teams/{t}/invite-guests/email` (guests: enterprise), `GET /teams/{t}` (invite_id) | invite_user, add_user_to_team | 069, mtl-yab0.10 |
| Team menu: Team settings (name, description, icon, open invite, allowed domains) | have; server-tested | `PUT /teams/{t}/patch`, `POST/DELETE /teams/{t}/image` | manage_team | 069, mtl-yab0.12 |
| Team menu: Manage members (roles, remove) | have; server-tested | `GET /teams/{t}/members`, `PUT /teams/{t}/members/{u}/schemeRoles`, `DELETE /teams/{t}/members/{u}` | manage_team_roles, remove_user_from_team | 069, mtl-wbm |
| Team menu: Leave team, create team, join with invite link | have; server-tested | `DELETE /teams/{t}/members/{u}`, `POST /teams`, `POST /teams/members/invite` | | 053, 069 |
| Teams rail, badges, order | have; server-tested | `/users/me/teams/unread` | | 053, mtl-vvrt |
| Integrations: incoming webhooks | have (mtl-b37.16); server-tested | `GET/POST /hooks/incoming`, `GET/PUT/DELETE /hooks/incoming/{id}` | manage_own_incoming_webhooks (+ manage_others_) | No regenerate: the URL is the hook's id |
| Integrations: outgoing webhooks | have (mtl-b37.16); server-tested | `GET/POST /hooks/outgoing`, `GET/PUT/DELETE /hooks/outgoing/{id}`, `POST /hooks/outgoing/{id}/regen_token` | manage_own_outgoing_webhooks (+ manage_others_) | |
| Integrations: slash commands (create, edit, regenerate token, delete) | have (mtl-b37.17); server-tested | `GET /commands?team_id=&custom_only=true`, `POST /commands`, `GET/PUT/DELETE /commands/{id}`, `PUT /commands/{id}/regen_token` | manage_own_slash_commands (+ manage_others_) | Tokens masked |
| Integrations: OAuth 2.0 apps | have (mtl-b37.18); server-tested | `GET/POST /oauth/apps`, `GET/PUT/DELETE /oauth/apps/{id}`, `POST /oauth/apps/{id}/regen_secret` | manage_oauth (+ manage_system_wide_oauth) | Secret shown once, at creation and regeneration |
| Integrations: Bot accounts (create, edit, disable, token) | partial: admin console list, create, edit, disable, enable, new token (mtl-b37.19), token list, revoke, disable, enable and owner change (mtl-b37.27), tested on a server; non-admin Integrations page missing; server-tested | `/bots`, `POST /bots/{id}/disable`, `POST /bots/{id}/assign/{user}`, `GET/POST /users/{bot}/tokens`, `POST /users/tokens/revoke\|disable\|enable` | create_bot, manage_bots / manage_others_bots | Phase 3 |
| Custom emoji: upload, delete, list | have; server-tested | `POST /emoji` multipart, `DELETE /emoji/{id}` | create_emojis, delete_emojis (+ delete_others_emojis) | 037, mtl-b37.20 |
| Keyboard shortcuts | have | | | mtl-l7d, mtl-84c0 |
| Do Not Disturb with expiry | have; server-tested | `PUT /users/{u}/status`, `PUT /users/me/status/dnd` | | 051 |
| Desktop notifications, badge, tray, autostart | have; server-tested | | | 003, mtl-htv, mtl-grx, mtl-aer |
| Link previews, YouTube | have; server-tested | `GET /posts/{id}/...`, post metadata | | 039, 042 |
| Bot message attachment cards | have; server-tested | post props.attachments | | mtl-bje, mtl-38ky |
| Multiple servers | partial; server-tested | | | add, switch, rename, remove; live unread counts, mentions and notifications from the others, one on screen at a time (spec 077) |
| Plugin UI: Calls, Boards, Playbooks, Polls (Matterpoll), GitHub, Copilot, Dice Roller | out | `/plugins/...` | | plugins; names only. Calls and Copilot were listed on the server |
| Channel banner, classification markings, data spillage (content flagging), auto-translation, AI recaps | out | | | enterprise / advanced features, feature-flagged on this server |
| Guest accounts (invite guests) | out | | | enterprise |

## 2. Admin: System Console (every sidebar entry seen)

Sidebar categories seen, in order: About, Reporting, User Management, System Attributes, Environment, Site Configuration, Authentication, Plugins, Integrations, Compliance, Experimental. (Billing/Subscriptions: not present on a self-hosted server; "Edition and License" only.) All config sections are one object: `GET /config`, change with `PUT /config` (whole object) or `PUT /config/patch` (docs); `GET /config/environment` lists the settings forced by environment variables (the console greys these out). `GET /config` hides secrets as a masked placeholder.

Config section names returned by `GET /config` (top-level keys, names only; the browser tool cut the list off after `TeamSettings`, so ThemeSettings, WranglerSettings and a few others that follow alphabetically were not seen): AIRecapSettings, AccessControlSettings, AnalyticsSettings, AnnouncementSettings, AutoTranslationSettings, CacheSettings, ClientRequirements, CloudSettings, ClusterSettings, ComplianceSettings, ConnectedWorkspacesSettings, ContentFlaggingSettings, DataRetentionSettings, DeliveryTrackingSettings, DisplaySettings, ElasticsearchSettings, EmailSettings, ExperimentalAuditSettings, ExperimentalSettings, ExportSettings, FeatureFlags (45 flags), FileSettings (63 keys), GitLabSettings, GoogleSettings, GuestAccountsSettings, ImageProxySettings, ImportSettings, IntuneSettings, JobSettings, LdapSettings, LocalizationSettings, LogSettings, MessageExportSettings, MetricsSettings, MobileEphemeralModeSettings, NativeAppSettings, Office365Settings, OpenIdSettings, PasswordSettings, PluginSettings, PrivacySettings, RateLimitSettings, SamlSettings, ServiceSettings (128 keys), SqlSettings, SupportSettings, TeamSettings. Field lists in the tables below are from the console pages (labels read on screen) completed from the public docs where a toggle's label did not show in the text read.

Phase column: P1/P2/P3 = delivery phase (see `spec.md`); L = later; out = out of scope.

### About and Reporting

| Page | Fields / behaviour | Status | Endpoint(s) | Perm | Phase |
|---|---|---|---|---|---|
| Edition and License | Shows edition ("Entry"), upload license, plans. | built, read-only (mtl-b37.2); no upload or trial; server-tested | `GET /license/client`, `GET /trial-license/prev` (obs); `POST /license` (docs) | sysconsole_read_about | P1 view only; upload and trial: never (commercial, owner uploads in the browser) |
| Workspace Optimization | Overall score; groups: Server updates, Configuration (SSL, session lengths), Workspace access (live URL test), Performance (search), Data privacy; each with Suggestions/Warnings/Problems and Learn more links | have: Site URL and HTTPS, session length, file storage, root, search size (mtl-b37.23; not run on a real server); no score, version check, automatic live test or licensed checks; server-tested | `GET /config`, `GET /license/client`, `GET /system/ping?get_server_status=true`, `GET /analytics/old?name=standard`, `GET /plugins` (obs: these are what the page loads) | sysconsole_read_reporting_site_statistics (+ about) | P1 (compute the same checks locally; no new endpoint) |
| System Statistics | Tiles: Total Activated Users, Licensed Seats, Total Teams/Channels/Posts/Sessions/Commands, Incoming/Outgoing Webhooks, Total Files and size, Daily/Monthly Active Users, WebSocket Conns, Master/Replica DB Conns, Calls stats; "Load Advanced Statistics"; charts (Total Posts, Active Users With Posts, etc.) | partial: counts, advanced on request (mtl-b37.2), daily charts on request (mtl-b37.24; not run on a real server); no seats or Calls stats; server-tested | `GET /analytics/old?name=standard&team_id=` and `name=extra_counts` (obs); `?name=post_counts_day|user_counts_with_posts_day|bot_post_counts_day` (docs) | sysconsole_read_reporting_site_statistics | P1 |
| Team Statistics | Team picker; Total Activated Users, Public/Private Channels, Total Posts, Active Users With Posts (chart), Recent Active Users, Newly Created Users | have: counts, members, five recently active and newest members (mtl-b37.2), daily charts on request (mtl-b37.24; not run on a real server); server-tested | `GET /teams/{id}/stats` (obs), `GET /analytics/old?name=...&team_id=` (docs), `GET /users?in_team=&sort=last_activity_at` (obs for the list) | sysconsole_read_reporting_team_statistics | P1 |
| Server Logs | Log format JSON or plain text; Reload Logs; Download Logs; filters; table Timestamp / Level / Message / Caller / Options; "Show last N errors" | have: newest first, download (mtl-b37.22), level and word search over the whole log (mtl-b37.30; not run on a real server); no plain/JSON switch, date or node filter; server-tested | `POST /logs/query` (obs, a newer logs endpoint); `GET /logs?page=&logs_per_page=` (docs); download via `GET /logs/download` (docs) | sysconsole_read_reporting_server_logs | P3 (P1 viewer is possible; moved with logs) |
| Reports > User report / Export | Export button on Users page; columns picker; date range ("Duration") | partial: server export with date range, needs a Professional licence (mtl-b37.22), with the page's search, role and status (mtl-b37.30; not run on a real server); no column picker | `GET /reports/users`, `GET /reports/users/count`, `POST /reports/users/export` (docs) | sysconsole_read_user_management_users | P3 |
| Audit logs view | Audit Logging config page is Beta (File Enabled, File Name, Advanced Logging) | missing | `GET /audits` (docs) | read_audits | later |
| Support packet | Download for support | have: saved to Downloads, system admins on a licensed server (mtl-b37.22), without the logs or with plugin data on request (mtl-b37.30; not run on a real server) | `GET /system/support_packet` (docs) | download support packet | later |

### User Management

| Page | Fields / behaviour | Status | Endpoint(s) | Perm | Phase |
|---|---|---|---|---|---|
| Users list | Header "N Users"; search box; Filters (count badge, "Filters (0)"), Columns chooser, Duration (date range), Export, "Revoke All Sessions"; columns: User details (display name, username, email), Member since, Last login, Last activity, Last post, Days active, Messages posted, Actions; row badges (System Admin, Member, Deactivated); pagination "Showing 1 - N of M users" with 10/20/50/100 per page | partial: list, search, role and status filters, paging, revoke all sessions, add user; export with a date range (see Reports); no columns chooser, no date range on the list; server-tested | `GET /users?page=&per_page=&sort=&active=&role=&in_team=&in_channel=` (obs), `GET /users/stats/filtered?include_bots=false&include_deleted=true` (obs), `POST /users/search` (docs), `GET /reports/users` (docs) | sysconsole_read_user_management_users | P1 |
| User detail ("User Configuration") | Header shows name and User ID; Username, Email, First Name, Last Name, Authentication Method (Email, MFA); buttons Reset Password, Remove MFA, Deactivate, Manage User Settings; Team Membership table (Add Team; Name, Type, Role; remove) ; custom profile attributes; Save | partial: view, actions, team membership; no custom profile attributes; server-tested | `GET /users/{id}`, `/users/{id}/teams`, `/users/{id}/teams/members`, `/users/{id}/custom_profile_attributes`, `/custom_profile_attributes/fields` (obs) | read: read_users; write: sysconsole_write_user_management_users | P1 view, P1 actions below |
| Deactivate / activate | Confirmation modal naming the user; deactivated users show badge | have (mtl-b37.5); server-tested | `PUT /users/{id}/active` body `{active:bool}` (docs) | sysconsole_write_user_management_users | P1 |
| Change role (Member, System Admin, plus manager roles) | `Manage Roles` | have (mtl-b37.5; several administrator roles at once: mtl-b37.25, tested with System admin and Custom group manager; the others need a licence); server-tested | `PUT /users/{id}/roles` body `{roles}` (docs) | manage_roles (+ write_user_management_system_roles for admin roles) | P1 |
| Reset password (send email or set) | | have (mtl-b37.5); server-tested | `PUT /users/{id}/password` (docs); `POST /users/password/reset/send` (docs, emails the user) | sysconsole_write_user_management_users | P1 (prefer send reset email; typed password masked, never stored or logged) |
| Remove MFA | | have (mtl-b37.5); server-tested | `PUT /users/{id}/mfa` body `{activate:false}` (docs) | | P1 |
| Verify email | | have (mtl-b37.5); whether it is verified, and the last password change, are sent to nobody but the user (mtl-cl0d); server-tested | `POST /users/{id}/email/verify/member` (docs) | | P1 |
| Revoke sessions (one / all) | "Revoke All Sessions" button on the list | have (mtl-b37.5; single and all users' mtl-b37.25; signing everyone out was run once by hand); server-tested | `POST /users/{id}/sessions/revoke/all`, `POST /users/sessions/revoke/all` (docs) | sysconsole_write_user_management_users | P1 |
| Create user | | have, system administrators (mtl-b37.15); server-tested | `POST /users` (docs) | | P2 |
| Update user fields (name, email, username, position) | | have (mtl-b37.5); server-tested | `PUT /users/{id}/patch` (docs) | | P1 |
| Permanently delete user | Only if the server allows API user deletion | missing | `DELETE /users/{id}?permanent=true` (docs) | | later (very destructive; type-the-name confirm) |
| Add user to team, change team role, remove from team | | have, from the user page (mtl-b37.25); server-tested | `POST /teams/{t}/members`, `PUT /teams/{t}/members/{u}/schemeRoles`, `DELETE /teams/{t}/members/{u}` (docs) | sysconsole_write_user_management_teams? / manage_team_roles | P1 |
| Manage user settings (edit someone's preferences) | Enterprise-ish button | missing | | | L |
| Groups | Page says "Connect AD/LDAP and create groups"; "Link Selected Groups"; the call failed on this server (LDAP not configured) | out | `GET /groups`, `/ldap/groups` | sysconsole_read_user_management_groups | out (enterprise) |
| Teams list | Search; Filters (Management type); columns Name, Management (Invite Only / Anyone can join), Edit; archived teams shown with "(Archived)"; pagination | partial: list, search, detail, archive/restore, access, domains, members and roles (mtl-b37.6); no Management filter, group sync is only named in the detail; server-tested | `GET /teams?page=&per_page=&include_total_count=` (docs); detail uses obs below | sysconsole_read_user_management_teams | P1 |
| Team detail | Team Profile (Team Name, Archive Team), Team Management (Sync Group Members; "Anyone can join this team"; "Manage membership with attribute based membership policies" [enterprise]; "Only specific email domains can join this team" + domain list), Groups (Add Group), Members list (Add Members, Filters by Name and Role, Remove, role dropdown), Save | partial: profile, access, domains, members and roles, archive/restore (mtl-b37.6), member search (mtl-rvsk); group sync is shown but cannot be set, no role filter; server-tested | `GET /teams/{id}` , `/teams/{id}/stats`, `/teams/{id}/groups`, `GET /users?in_team=`, `POST /teams/{id}/members/ids`, `GET /teams/{id}/access_control/policy` (obs); `PUT /teams/{id}/patch`, `PUT /teams/{id}/privacy`, `DELETE /teams/{id}` (archive) and `?permanent=true`, `POST /teams/{id}/restore` (docs) | sysconsole_write_user_management_teams | P1 view + members; P1 archive/restore/privacy |
| Channels list | Search; Filters (Team, Management, public/private/archived); columns Name, Team, Management (Manual Invites / Group Sync), Edit; pagination | partial: list, search, type and archived filters, detail, archive/restore, privacy, members and roles (mtl-b37.7); no Team filter, group sync is only named in the detail; server-tested | `POST /channels/search` or `GET /channels?include_deleted=true&page=&per_page=` (docs) | sysconsole_read_user_management_channels | P1 |
| Channel detail | Channel Profile (Name, Team, Archive Channel), Advanced Access Control with channel permission toggles per role: Create Posts, Post Reactions, Manage Members, Channel Mentions, Manage Bookmarks ("channel moderation"; Members and Guests columns); Channel Management (Sync Group Members; Public/Private switch "Use this switch to change this channel from public to private"); Members (Add Members, filters, role, remove); Save | have: moderation is edited on the Permissions page (mtl-b37.14), member search (mtl-rvsk); group sync is shown but cannot be set; server-tested | `GET /channels/{id}`, `/channels/{id}/groups`, `/channels/{id}/moderations` (obs); `PUT /channels/{id}/moderations/patch`, `PUT /channels/{id}/privacy`, `DELETE /channels/{id}`, `POST /channels/{id}/restore`, `POST /channels/{id}/members`, `DELETE /channels/{id}/members/{u}`, `PUT /channels/{id}/members/{u}/schemeRoles` (docs) | sysconsole_write_user_management_channels | P1 view, members, privacy, archive/restore; P2 moderation edit. Moderation needs a licensed server |
| Permissions: schemes | "Permission Schemes": System Scheme (Edit Scheme), Team Override Schemes (create, edit, delete) | built: viewer (mtl-b37.8), permissions of an override scheme (mtl-b37.14), create, rename, describe, delete, teams (mtl-b37.31); needs a licence; not run on a real server; server-tested | `GET /schemes?scope=team&page=&per_page=` (obs); `POST /schemes`, `GET/DELETE /schemes/{id}`, `PUT /schemes/{id}/patch`, `GET /schemes/{id}/teams`, `PUT /teams/{id}/scheme` (server source) | sysconsole_read_user_management_permissions / write | P1 viewer, P2 edit |
| Permissions: system scheme editor | Tabs: All Members, Channel Administrators, Team Administrators, System Administrator, Guests; permission groups (Teams: Add Team Members, Create Teams, Manage channel membership policies; Manage Public Channels: Create Channels, Manage Channel Settings, Manage Channel Members, Archive Channels, Convert to private; Private Channels; Posts; Integrations & Customizations; Emoji; Bots; ...); Reset to defaults; Save | partial: editor for guests, members, channel and team admins (mtl-b37.14) with Reset to defaults, bookmark and custom-group permissions (mtl-b37.32), playbook, run, agent, shared-channel, others' webhook and slash command and file-edit permissions (mtl-b37.34), playbook and run administrators (mtl-b37.39), saved and reset on a real server; System Administrator read-only; server-tested | `GET /roles/name/{name}` (obs via `POST /roles/names`), `PUT /roles/{id}/patch` (docs) | sysconsole_write_user_management_permissions | P1 viewer, P2 edit |
| System Admins / Roles (system roles page) | Assign System Admin, System Manager, User Manager, Read-only Admin (Enterprise) | partial (mtl-b37.25): who holds each role and what it allows, roles given on the user page; what a delegated role allows cannot be changed yet; the holders list and the licence refusal were run on a real server; server-tested | `GET /users?role=`, `POST /roles/names`, `GET /license/client`, `PUT /users/{id}/roles` | sysconsole_write_user_management_system_roles | P1 |

### System Attributes (new area, enterprise-gated)

| Page | Status | Endpoint(s) | Phase |
|---|---|---|---|
| Attribute Management ("Define an attribute once, then choose which resources can use it"; New attribute) | out | `/custom_profile_attributes/fields`, `/properties/groups/access_control/system/fields?target_type=system` (obs) | L (enterprise) |
| Session Attributes | out | | L |
| Attribute-Based Access (enable, audit logging for policy decisions, sync job interval, refresh interval, user-managed attributes) | out | `/access_control_policies/...` (obs: autocomplete/fields) | L |

For the settings pages below, "one setting of it server-tested" means that the test saves, reads back and puts back one harmless setting of the page. Tried on the test server for these pages as a whole (`src/admin/testserver/console.rs`): 35 settings with a value the server refuses, each named and nothing saved; a setting locked by the environment; one the server silently keeps.

### Environment

| Page | Fields (names only) | Special actions | Status | Perm area | Phase |
|---|---|---|---|---|---|
| Web Server | Site URL, Listen Address, Connection Security, TLS Certificate File, TLS Key File, Use Let's Encrypt, Let's Encrypt Certificate Cache File, Forward port 80 to 443, Read Timeout, Write Timeout, Maximum Payload Size, Webserver Mode, Enable Gzip, Enable Insecure Outgoing Connections (via TLS), Managed Resource Paths, Minimum desktop app version | **Test Live URL**, **Reload Configuration From Disk**, **Purge All Caches** | built (mtl-b37.9); action buttons built (mtl-b37.12) and run on the test server; server-tested | environment_web_server | P2 edit; actions P2 |
| Database | Driver Name, Data Source (secret), Max Idle/Open Connections, Query Timeout, Analytics Query Timeout, Max Connection Lifetime and Idle Time, Minimum Hashtag Length, Disable database search, Active Search Backend | **Recycle Database Connections** | built (mtl-b37.9); action button built (mtl-b37.12) and run on the test server; server-tested | environment_database | P2 view (secret masked); recycle P2 |
| Elasticsearch / search | (Enterprise: 30 keys in config) | Test connection, Index now, Purge | out |  | L |
| File Storage | File Storage System (local, S3), Local directory, Maximum File Size, Enable document search by content, content extraction timeout, S3 fields (bucket, region, access key, secret key: secrets) | **Test Connection** | built (mtl-b37.9); action button built (mtl-b37.12); on the test server S3 was tried against a stand-in only (success, failure, over 30 s); server-tested | environment_file_storage | P2 |
| Image Proxy | Enable Image Proxy, Image Proxy Type (local / atmos-camo), URL, Options |  | built (mtl-b37.9); only the local proxy exists (the server refuses atmos/camo); server-tested | environment_image_proxy | P2 |
| SMTP | SMTP Server, Port, Username, Password (secret), Connection Security, Skip server certificate verification, Enable SMTP auth, Enable email batching etc. | **Test Connection** (sends a test email) | built (mtl-b37.9); action button built (mtl-b37.12); on the test server a failing test, emptying the password and refused values were tried; server-tested | environment_smtp | P2 |
| Push Notification Server | Enable Push Notifications, Push Notification Server location (US / DE / custom), Server URL, Large Channel Notification Threshold |  | built (mtl-b37.9); one setting of it server-tested | environment_push_notification_server | P2 |
| High Availability | (Enterprise: ClusterSettings, 11 keys) |  | out |  | L |
| Rate Limiting | Enable Rate Limiting, Maximum Queries per Second, Maximum Burst Size, Memory Store Size, Vary by Remote Address, Vary by HTTP header |  | built (mtl-b37.9); saved on the test server; works after a restart (tried by hand); server-tested | environment_rate_limiting | P2 |
| Logging | Output logs to console, Console Log Level, JSON format, Output logs to file, File Log Level, File Log Directory, Enable Webhook Debugging, Enable Diagnostics, Advanced Logging (JSON) |  | built (mtl-b37.9); one setting of it server-tested | environment_logging | P2 |
| Session Lengths | Extend session length with activity, Session idle timeout, Session Length AD/LDAP and Email (hours), Mobile, SSO, Session Cache (minutes) |  | built (mtl-b37.9); one setting of it server-tested | environment_session_lengths | P2 |
| Performance Monitoring | Enable Performance Monitoring, Listen Address |  | built (mtl-b37.9); tried by hand on the test server; works at once; one setting of it server-tested | environment_performance_monitoring | P2 (page could not be scripted in the browser; the setting group is MetricsSettings) |
| Developer | Enable Testing Commands, Enable Developer Mode, Enable Client Debugging, Allow untrusted internal connections to (list) |  | built (mtl-b37.9); server-tested | environment_developer | P2 (the untrusted-connections list is a security setting: extra confirm) |
| Mobile Security | Biometric / jailbreak / screen-capture toggles, Microsoft Intune (Enterprise Advanced: Auth Provider, Tenant ID, Client ID) |  | out | environment_mobile_security | L |
| Environment overrides | Fields set by an environment variable are read-only in the console | n/a | have: locked (mtl-b37.3); server-tested |  | P2 (`GET /config/environment`, obs) |

### Site Configuration

| Page | Fields (names only) | Status | Phase |
|---|---|---|---|
| Customization | Site Name, Site Description, Enable Custom Branding, Brand image (upload), Custom Brand Text, Enable Custom Terms/Help links, Allowed Themes, Default Theme, Allow users to set custom themes, Help Link, Terms of Use Link, Privacy Policy Link, About Link, Forgot Password Custom Link, Report a Problem (link + type), Mattermost Apps Download Page Link, Android/iOS App Download Link, Enable app download splash page, Enable Guest/... | have: text, link and theme settings (minimum desktop app version is on Web Server), brand image shown, replaced and removed (mtl-b37.29; run on the test server); server-tested | P2 |
| Localization | Default Server Language, Default Client Language, Available Languages, Enable experimental locales | built (mtl-b37.9); experimental locales are no longer a server setting; one setting of it server-tested | P2 |
| Users and Teams | Max Users Per Team, Max Channels Per Team, Enable users to create teams, Enable users to open DMs with (any / same team), Teammate Name Display, Lock Profile Fields for Email Users, Enable users to view archived channels, Allow Custom Status, Enable Custom Status expiry, User Status Away Timeout, User Statistics Update Time, Delete Account Link, Enable Last Active Time | built (mtl-b37.9); team creation, archived channels, status expiry and statistics time are no longer server settings; one setting of it server-tested | P2 |
| Notifications (under Environment in the sidebar) | Show @channel/@all confirmation, Enable email notifications, Enable preview mode banner, Enable email batching (+Buffer Size, Interval), Email Notification Contents, Notification Display Name, From Address, Support Email, Reply-To, Footer Mailing Address, Push Notification Contents | built (mtl-b37.9); one setting of it server-tested | P2 |
| Classification Markings | Enterprise Advanced | out | L |
| System-wide Notifications (announcement banner) | Enable, Banner Text, Banner Color, Banner Text Color, Allow Banner Dismissal | built (mtl-b37.9); one setting of it server-tested | P2 |
| Emoji | Enable Emoji Picker, Enable Custom Emoji, Restrict custom emoji creation | built (mtl-b37.9); who may create emoji is a permission (mtl-b37.14); one setting of it server-tested | P2 |
| Posts | Threads (Automatically Follow Threads, Threaded Discussions: Disabled / Enabled (Default Off) / Enabled (Default On) / Always On), Drafts and Scheduled Posts (server drafts sync, Scheduled Posts), Message Priority and Persistent Notifications (max recipients, frequency, total per post), Burn-on-Read (Enterprise Advanced: duration, max TTL), Allow editing posts / edit time limit, Allow users to delete (per setting), Link previews, Image previews, Inline image preview, Show emoticons, Link Metadata, Message Export timeout | built (mtl-b37.9); who may edit or delete posts is a permission (mtl-b37.14); server-tested | P2 |
| Data Spillage Handling (content flagging) | Content reviewers, notifications (Enterprise Advanced) | out | L |
| File Sharing and Downloads | Allow File Sharing, Enable File Search, Allow download of all file types on mobile | built (mtl-b37.9); server-tested | P2 |
| Public Links | Enable Public File Links, Public Link Salt (secret) + **Regenerate** (invalidates all links: strong confirm) | built: enable, and salt regeneration (mtl-b37.12); server-tested | P2 |
| Notices | Enable Admin Notices, Enable End User Notices | built (mtl-b37.9); not run against a real server | P2 |

### Authentication

| Page | Fields (names only) | Status | Phase |
|---|---|---|---|
| Signup | Enable Account Creation, Restrict to email domains, Enable Open Server, Enable Email Invitations, **Invalidate pending email invites** | built (mtl-b37.9): warnings; invite invalidation (mtl-b37.12); server-tested | P2 |
| Email | Enable account creation with email, Require Email Verification, Enable sign-in with email, Enable sign-in with username | built (mtl-b37.9): warnings, lock-out guards; server-tested | P2 |
| Password | Minimum Password Length, Requirements (lowercase, uppercase, number, symbol) with live error-message preview, Maximum Login Attempts, Enable Forgot Password Link | built (mtl-b37.9): warnings; a sentence says what a new password will need; server-tested | P2 |
| MFA | Enable MFA, Enforce MFA | built (mtl-b37.9): warnings, lock-out guards; server-tested | P2 (enforce: warn it locks users out until they enrol) |
| Guest Access | Enable Guest Accounts, Hide guest tag, Whitelisted Guest Domains, Enforce MFA, passwordless magic links | out (enterprise) | L |
| AD/LDAP (wizard: Connection Settings, User Filters, Account sync, Group Synchronization, Sync Performance, Sync History) | 33 keys | out | L |
| SAML 2.0 | 31 keys, certificates upload | out | L |
| OpenID Connect | Select service provider (None, GitLab, Google Apps, Entra ID, OpenID Connect other) | out (enterprise for most); GitLab/Google/Office365 settings exist | L |

### Plugins

| Page | Fields / behaviour | Status | Endpoint(s) | Phase |
|---|---|---|---|---|
| Plugin Management | Enable Plugins, Require Plugin Signature, Enable Automatic Prepackaged Plugins, Upload Plugin (drop a bundle), Enable Marketplace, Enable Remote Marketplace, Marketplace URL, Installed Plugins list with name, id, version, description, status line ("This plugin is not enabled"), actions Enable / Disable, Remove, Settings; "Plugin disabled by feature flag" | partial (mtl-b37.21): list, status, enable, disable, remove; server-wide switches (mtl-b37.36), the one for plugins before login included (mtl-b37.41), with the marketplace URL and uploads shown only; no per-plugin settings, upload or marketplace browsing; switches and single plugins were run on the test server; server-tested | `GET /plugins`, `GET /plugins/statuses`, `GET /plugins/webapp` (obs); `POST /plugins/{id}/enable|disable`, `DELETE /plugins/{id}`, `POST /plugins` (multipart), `GET /plugins/marketplace` (docs) | P3 enable/disable/remove/list; upload later |
| Per-plugin settings pages (Antivirus, Apps, Calls, Channel Export, Copilot, Dice Roller, GitHub, Matterpoll) | plugin-defined schema | out | | out (plugin) |

### Integrations (admin)

| Page | Fields | Status | Endpoint(s) | Phase |
|---|---|---|---|---|
| Bot Accounts | Enable Bot Account Creation, Disable bot accounts when owner is deactivated | have: both, folded above the list of accounts (mtl-b37.40); server-tested | config | P3 |
| Integration Management | Enable Incoming Webhooks, Enable Outgoing Webhooks, Enable Outgoing OAuth Connections, Enable Custom Slash Commands, Enable OAuth 2.0 Service Provider, Enable OAuth 2.0 Dynamic Client Registration, DCR Redirect URI Allowlist, Integration request timeout, Enable integrations to override usernames and profile picture icons, Enable Personal Access Tokens, Maximum Personal Access Token Lifetime (days), **Revoke non-compliant tokens** (shows "none need revoking") | have: settings, token revocation and OAuth apps (mtl-b37.18); server-tested | config + `GET /users/tokens/non_compliant/count`, `POST /users/tokens/non_compliant/revoke` (12.0 or newer) | P3 |
| GIF | Enable GIF Picker | built (mtl-b37.9); one setting of it server-tested | config | P3 |
| CORS | Enable cross-origin requests from, CORS Exposed Headers, Allow Credentials, CORS Debug | built (mtl-b37.9); saved on the test server; works after a restart (tried by hand); server-tested | config | P3 |
| Embedding | Frame Ancestors | built: Frame Ancestors, on the CORS page | config | P3 |

### Compliance

| Page | Status | Phase |
|---|---|---|
| Data Retention Policy | out: page itself says "with Mattermost Enterprise", start-a-trial CTA | L |
| Compliance Export | out (same) | L |
| Audit Logging (Beta: File Enabled, File Name, Advanced Logging; needs restart) | partial/out | L |
| Custom Terms of Service | out (same) | L |

### Experimental

| Page | Fields | Status | Phase |
|---|---|---|---|
| Features | Allow Authentication Transfer, Link Metadata Timeout, Enable Automatic Replies, Enable Default Channel Leave/Join System Messages, Status and Profile Fetching Poll Interval, Primary Team, Disable Apps Bar, Disable data refetching on browser refocus, Disable Wake Up Reconnect Handler, Delay Channel Autocomplete, YouTube Referrer Policy, Enable Mobile Watermark | partial: settings built, not every one; one setting of it server-tested | P2 (read) / L |
| Feature Flags | Read-only table Flag / Value (about 45 flags, for example AutoTranslation, BurnOnRead, ContentFlagging, ChannelAttributes, ClassificationMarkings ...) | have, read-only (mtl-b37.3); server-tested | P1 read-only (cheap: the table shows `FeatureFlags` of `GET /config`) |

## 3. Cross-cutting behaviours worth copying

| Behaviour | Where seen | Our version |
|---|---|---|
| Sections shown only if the role has `sysconsole_read_*`; "write" missing makes the page read-only | Roles API (system_manager, read-only admin exist) | Hide or read-only by permission, from `/roles/names` for the roles in `/users/me`. |
| Fields set by environment variables are locked | `GET /config/environment` called on every page | Show a lock and the reason; never offer to edit. |
| Secrets are masked and left unchanged on save | Database Data Source, SMTP password, Public Link Salt (`***` placeholder, Regenerate button) | Never print or store; send nothing for a secret field unless the admin typed a new value. |
| Test buttons next to a section: Test Live URL, Test Connection (file storage, SMTP) | Environment pages | Run with a confirm that says what leaves the server (a real email, a real S3 write); show the server's error text as-is (hostile text rules apply). |
| Save is per page; "unsaved changes" guard on navigation | all pages | Staged edit buffer per section, diff shown on Save. |
| Restart-required notes ("Changing properties in this section will require a server restart") | Audit Logging, others | Show a banner after save for settings the server flags. |
| Empty states with a clear call to action | "No attributes yet. Click New attribute"; "No groups specified yet"; "No personal access tokens currently need to be revoked" | Copy tone. |
| Archived rows are marked, not hidden, in team and channel lists | Teams list "(Archived)" | Same, with a filter. |
| Destructive actions: Deactivate, Archive, Remove from team, Regenerate token | user, team, channel pages | Confirm dialog that names the target and the effect; the confirm button repeats the verb. |
| Advanced stats are loaded on demand ("Load Advanced Statistics") | System Statistics | Same: one cheap call first. |
| Server Logs can be filtered by level and downloaded | Server Logs | Bound the line count and text length; strip control and bidi characters. |
| A page that cannot load says why ("Failed to retrieve LDAP groups. Please check your logs") | Groups | Show the server's message (cleaned), not a blank page. |
| Slash command list shows tokens in clear | Slash Commands (web) | **Do not copy**: mask, copy-to-clipboard on demand only. |

## 4. Out of scope (plugin or enterprise), names only

Plugins: Calls, Boards, Playbooks, Copilot (AI), GitHub, Matterpoll, Antivirus, Apps framework, Channel Export, Dice Roller. Enterprise: AD/LDAP and groups, SAML, OpenID (non-basic), Guest Access, Data Retention, Compliance Export and Monitoring, Custom Terms of Service, High Availability (cluster), Elasticsearch/search backends, Attribute-Based Access and System Attributes, Classification Markings, Data Spillage Handling (content flagging), Burn-on-read, Mobile Security/Intune, Auto-Translation, AI Recaps, Message Export, Connected Workspaces, Channel banner, Billing and Subscriptions (cloud only). They stay listed in the console menu only as "Not available in matterless" entries if the server enables them (decision in spec.md, open question 3).

## 5. Phased delivery

| Phase | Content | Beads (see `spec.md`) |
|---|---|---|
| 1 | Admin shell (left menu, collapsible, permission gating, no window resize), About/Edition, Workspace Optimization, System and Team Statistics, read-only config viewer (all sections, includes Feature Flags), Users (list, search, filters, detail, deactivate, roles, reset password, remove MFA, verify email, sessions), Teams (list, detail, archive/restore, privacy, members), Channels (list, detail, privacy, archive/restore, members), Permission schemes viewer | A1-A9 |
| 2 | Config edit engine (patch, diff, confirm, env locks, server validation), Site Config sections, Environment sections with test actions, Authentication (non-enterprise), permission scheme editor and channel moderation edit, create user | B1-B6 |
| 3 | Integrations (incoming/outgoing webhooks, slash commands, OAuth apps, bots, tokens), custom emoji management, plugin management, server logs, user report export | C1-C7 |
| Non-admin | Gaps in section 1 (team management, channel management, security settings, reminders, bookmarks, mentions, priority, forward) | N1-N10 |
| Later | Enterprise list in section 4 | none (decide per request) |
