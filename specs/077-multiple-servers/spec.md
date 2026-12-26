# Multiple servers (bead mtl-v69)

**Status**: Implemented. The live connection runs against the test server, one server under two names (docs/testing.md); two different servers were not tried.

Add, switch, rename and remove Mattermost servers, and see which of the others has something unread.

## What the user sees
- A server button under the teams on the rail: the list of servers (current one ticked), **Add server…**, **Rename this server…**, **Remove** for each other one (asks first). Its badge sums the other servers: a count of mentions, else a dot. The app badge (Dock, taskbar, tray, title) adds them to the current server's.
- A direct message or mention on another server raises a notification that starts with the server's name; a click goes there.
- The login form lists the other servers, so you can leave a server you are not signed in to (or cancel **Add server**).

## Design: one session on screen at a time
Switching, and signing out, builds a **new `App`** (`App::start_over`: new worker, channels and every cache), rather than resetting the old one field by field. State added later is isolated by construction. The old worker gets `Abandon` (or `Logout` when the sign-in is not kept: "Stay signed in" is off, or its token could not be saved) and its answers, live events and notification clicks go to a channel nobody applies. Two things are still heard from that channel: that the sign-out failed, and the updater's answers, which belong to no session. A pasted picture that was in no box yet is deleted. After a sign-out the login form keeps its address and **Stay signed in**. egui's own memory (text box undo history, image caches) is cleared.

Carried over on purpose (device-wide, not server data): the app's clock and whether the window has the focus, the link inbox, the quit hook's flag, the sign-in attempt counter, the update check, video volume, the app badge last sent, the tray icon with its signals (the tray menu, the Dock and Quit hold them), sign-outs that failed, the clicked notification, the other servers' last totals, the queue of keychain changes and a running removal of a server (a sign-out can come while the keychain is asked; a switch waits for it). The connections to the other servers are made anew.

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

## The other servers live (bead mtl-l5zh, `src/servers_live.rs`)
Each other server with a kept sign-in has one thread with its own `Client` (that server's address and token) and one WebSocket, run by the same `ws_loop` as the server on screen: same certificate checks, proxy rules, size limits, ping and reconnect waits (3 s doubling to 60 s, plus up to half). Servers without a kept sign-in have no thread. Dropping the `Link` (removed, switched to, app closing) silences the thread's events and closes its socket at once.

The thread keeps no message, name or channel, only: my user id, my notification settings and Do Not Disturb there, at most 500 channels' notification settings, and the last totals. It sends these events, all tagged with the server's address:
- `ServerUnread`: the totals from `GET /users/me/teams/unread?exclude_team=none&include_collapsed_threads=<on there?>` (server source: `GetChannelUnreadsForAllTeams` filters `TeamId <> exclude_team`, so a value that is no team keeps direct messages, whose `TeamId` is empty). Asked for when connected, after an event that changes them (`multiple_channels_viewed`, `post_unread`, thread and mute changes, a new mention), at most every 10 s, and every 10 min in any case. A new message raises them at once. While the connection cannot be made they are asked for at most once a minute.
- `ServerPost`: a message that may deserve a notification, judged by `notify::decide` with that server's settings. The event's `mentions` naming me counts as a mention (not for a direct message, which always does), and `followers` (collapsed threads only) makes a reply worth a notification. The threads know the app's Alerts switch and level and send only what it would show. The app shows at most one per channel every 3 s and 5 per server in 10 s, titled with the server's name.
- `ServerEnded`: a second 401 (to any request or on the connection) at least 5 minutes after the first with no good count between, or a saved sign-in that is missing or cannot be read. The thread ends and the list says why.

Failures: a busy server (429) is left alone for as long as it asks; a channel whose settings cannot be read sends nothing and is asked about again after 10 min, other unknown channels after 60 s; without my status (Do Not Disturb) nothing is notified but the counts go on, and a 404 means the server has statuses switched off; without my user and thread setting nothing is judged or counted (a setting I never changed is a 400, the server's default); an answer that is no list keeps the last count.

A click is kept in one slot that outlives the switch: the app switches (or says why not) and opens the message as a `mattermost://` link, which waits for the sign-in and channel list and changes team if needed.

A server that was unreachable gives one summary after the reconnect (`Live::sum_up`): the rise of the mention count, muted channels left out.

## Tests
`src/servers.rs`: the config moves (park, switch, adopt, remove), a single-server file loads unchanged, the backup has no drafts; a switch leaves no posts, drafts, pictures, names, undo history or pending link behind, a late event from the old worker's channel is not seen, drafts come back on return; refused switches; the app badge; which notifications show; a click's switch and message.

`src/servers_live.rs`: unread totals, request rate, the app's switches, and two fake servers on 127.0.0.1: each gets only its own token, events carry the right address, a muted channel is silent, a dropped link closes its socket at once and does not reconnect; a table of what a message does (mentions, mutes, threads, Do Not Disturb, my own posts, the app's level); 401, 429 and unreadable answers. `idle_cost` (ignored) measures the idle cost. The reconnect waits are tested in `src/api.rs`.
