# Multiple servers (bead mtl-v69)

Add, switch, rename and remove Mattermost servers, and see which of the others has something unread.

## What the user sees
- A server button under the teams on the rail: the list of servers (current one ticked), **Add server…**, **Rename this server…**, **Remove** for each other one (asks first). Its badge sums the other servers: a count of mentions, else a dot.
- The login form lists the other servers, so you can leave a server you are not signed in to (or cancel **Add server**).

## Design: one signed-in session at a time
Switching builds a **new `App`** (new worker, channels and every cache), rather than resetting the old one field by field. State added later is isolated by construction. The old worker gets `Abandon` (or `Logout` when the sign-in is not kept: "Stay signed in" is off, or its token could not be saved) and its answers, live events and notification clicks go to a channel nobody applies. egui's own memory (text box undo history, image caches) is cleared.

Carried over on purpose (device-wide, not server data): the link inbox, the quit hook's flag, the sign-in attempt counter, the update check, video volume, the app badge last sent, the tray icon with its signals (the tray menu, the Dock and Quit hold them), and sign-outs that failed.

## Storage
- `config.json`: the top-level fields stay the current server's, so a single-server file is unchanged and keeps its session. New: `name`, and `others`, one entry per other server: address, name, user, stay signed in, token login, last team and channels, unsent drafts, recent searches. The backup copy strips drafts and searches from these too.
- Keychain: unchanged, one entry per server address (so one account per address).
- Settings (theme, text size, notifications...) are for the app, not per server.
- Signing in to a new address on a form whose server differs keeps the old entry when there are others (with one server it replaces it, as before).

An older version ignores `others` and `name`: going back loses the other servers' entries and their unsent drafts.

## Refused switches (nothing typed is lost)
A switch is refused, with the reason on the status line, while: files are waiting or uploading, a message is unsent or being sent, a message is being edited, a scheduled message is being saved or was refused, burn-on-read text is typed (never saved), admin changes are typed, a file picker is open, an update is downloading, or text is typed and drafts are not kept. Unsaved edits left by a channel switch are warned about once; asking again discards them. The server button is off until the session is known.

## Removing
The saved sign-in is read and deleted on a thread, since the system may ask for permission; until it answers no switch and no second removal starts.

Deletes its saved sign-in (if there was one and that fails, the entry stays, so it can be tried again; a failed read only warns), removes the entry with its drafts, and ends the session on the server in the background (never for a personal access token). A sign-out the server did not confirm, here or on a switch, is told on the status line, once no sign-in is running. Only another server can be removed: switch away first.

## Unread on the other servers
Every 60 s, one thread asks each other server with a saved sign-in for `GET /api/v4/users/me/teams/unread?exclude_team=none` (server source: `GetChannelUnreadsForAllTeams` filters `TeamId <> exclude_team`, so a value that is no team keeps direct messages, whose `TeamId` is empty). Each answer is tagged with that server's address and uses only its own token. A 401 stops asking that server.

Not done (bead): live connections and notifications for the other servers, and their counts in the dock or taskbar badge.

## Tests
`src/servers.rs`: the config moves (park, switch, adopt, remove), a single-server file loads unchanged, the backup has no drafts; a switch leaves no posts, drafts, pictures, names, undo history or pending link behind, a late event from the old worker's channel is not seen, drafts come back on return; refused switches; unread totals.
