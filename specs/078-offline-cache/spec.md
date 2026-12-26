# Spec 078: A saved copy of recent messages for reading offline

Bead `mtl-ybrw`. This is the first time message text goes on the disk, so what is not needed is left out.

## What the user sees
- **Settings > Advanced > Keep recent messages on this computer for reading offline.** Off by default. Turning it off deletes every copy at once, of every server.
- With no connection, at the start or after it dropped, a channel or thread opened before shows its saved copy, under the line **Offline: saved copy from <time>**. A file or card shows as a line of text that says it is not in the copy.
- Sending works as always without a connection: the message stays, marked **Not sent**, with **Retry**.
- When the connection returns the channel is loaded as usual and takes the place of the copy.

## What is stored
Per channel opened: its newest messages as loaded (id, author, text, times, reply count, whether a bot wrote it, how many files and cards it had) and the newest replies of the threads opened in it, with the user names of the authors. Per account: my id and user name, my teams' names, and the channels that have a copy.

| Bound | Value |
|---|---|
| Messages per channel | 200, the newest |
| Threads per channel | 5, the last opened, 100 replies each (the newest) and the first message |
| One file | 1 MiB: threads go first, then the oldest messages |
| Channels per account | 50; the one opened longest ago goes |
| One account | 50 MiB, and a list of at most 256 KiB |

Not stored: burn-on-read messages, not even that there was one; notices such as "joined the channel"; messages only I can see; pictures, files, cards and previews; reactions; drafts and unsent messages; the sign-in token, email address or anything else of the sign-in.

## Where, and what protects it
`<cache folder>/matterless/offline/<hash of the server address>/<my user id>/`: `index.json` and one file per channel. The cache folder is the system's own (`~/Library/Caches`, `~/.cache`, `%LOCALAPPDATA%`), so it is not in roaming profiles, and most backups leave it out.

**The copy is plain text.** What protects it is: folders 0700 and files 0600 (on Windows the user profile's access list, which lets in the user, administrators and the system), and the disk's encryption if that is on. Programs the user runs can read it. It is not encrypted by the app: a key beside the data would protect nothing, and one in the keychain (as for the token) is more than this version takes on. Settings and the help say so.

A file read back is taken for hostile: at most its size limit is read, unknown fields, too many entries, a bad id, another owner or another channel make it invalid, and texts and names go through the same readers as the server's. An invalid file is deleted and ignored. It holds no picture addresses and no buttons.

## Rules
1. Nothing is written unless the switch is on, **Stay signed in** is on, and the app may store a sign-in (so not with `MATTERLESS_NO_KEYCHAIN=1` nor in the demo).
2. One folder per server and user id, with both inside each file. The copy shown without a connection is that of the user who signed in last on that server (`offline_user` in the settings); signing in as somebody else deletes the other's.
3. **Deleted or burned:** out of every file as soon as the event is handled. **Edited:** the text is replaced. If the event was missed: when a channel is loaded again, its file holds only what was loaded in this session. In the threads kept from before, a reply that should be among the loaded messages and is not goes; a thread goes as a whole when its first message is missing so, or counts fewer replies than it did.
4. **Left, removed, archived:** the file goes with the event, and when the team's channel list no longer has the channel or I am no longer in its team.
5. Signing out (also when the server ends the session, or refuses the saved one, also on a server that is not on screen) deletes this account's copies. So do removing a server and signing in to another one in its place. Switching servers keeps them. What a crash or a failed deletion left is deleted at the next start.
6. A copy never notifies, counts as unread or marks anything as read. Its messages cannot be edited here. They are not saved again.
7. Real messages replace the copy as a whole; the view stays where it is if its first message is among them.
8. Writing is done on the app's own pool, at most every 5 seconds for the open channel, in order. Reading is one bounded file at the click that opens the channel. Nothing is read before the first frame, or per frame.

## Starting without a connection
If the saved sign-in cannot be tried because the server is unreachable (not: refused), and there is a copy, the session starts anyway with the unverified token. It behaves like a session whose connection dropped: the live connection is tried again by itself, commands fail in their usual ways, and a server that answers "session over" twice ends it. Once the connection is up the account is read as at a sign-in. If it is not the copy's user, everything shown is dropped.

## Known limits
- A message deleted or edited while this app was not connected to its server, or while another server was on screen, stays in the copy of a channel until that channel is loaded again, or its copy is evicted.
- With collapsed reply threads a channel's page has no replies, only their number: when one reply was deleted unnoticed and another one written, the deleted one stays until the thread is opened again.
- After a reload only what was loaded since is in the copy: often the last 60 messages, not 200.
- With the list scrolled to its very top the view can move by a few rows when older messages arrive above it, as with **Load earlier messages** (`mtl-8ye9`).
- Files that were deleted can be recovered from an unencrypted disk, as with any file.
- A server that neither answers nor refuses takes about 10 seconds to count as unreachable.

## Tests
`src/offline.rs`, `src/offline_ui.rs`, and against the test server `src/testserver/offline.rs`.
