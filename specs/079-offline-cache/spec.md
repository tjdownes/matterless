# Spec 079: A saved copy of recent messages for reading offline

**Status**: Merged into `next` (PR 175), not yet released; the real keychain has not been tried by hand.

Bead `mtl-ybrw`. This is the first time message text goes on the disk, so what is not needed is left out.

## What the user sees
- **Settings > Advanced > Keep recent messages on this computer for reading offline.** Off by default. Turning it off deletes every copy at once, of every server.
- With no connection, at the start or after it dropped, a channel or thread opened before shows its saved copy, under the line **Offline: saved copy from <time>**. A file or card shows as a line of text that says it is not in the copy. A webhook's message is shown under its owner's name, marked *(posted by a webhook)*: the name it posted under is not kept.
- Sending works as always without a connection: the message stays, marked **Not sent**, with **Retry**.
- When the connection returns the channel is loaded as usual and takes the place of the copy.

## What is stored
Per channel opened: its newest messages as loaded (id, author, text, times, reply count, when it last changed, whether a bot or a webhook wrote it, how many files and cards it had) and the newest replies of the threads opened in it, with the user names of the authors. Per account: my id and user name, my teams' names, the channels that have a copy, and when the server last answered for the account. Private channels and direct messages are channels like any other here.

| Bound | Value |
|---|---|
| Messages per channel | 200, the newest |
| Threads per channel | 5, the last opened, 100 replies each (the newest) and the first message |
| One file | 1 MiB: threads go first, then the oldest messages |
| Channels per account | 50; the one opened longest ago goes |
| One account | 50 MiB, and a list of at most 256 KiB |
| Age | 14 days since the server last answered for the account |

Only the message types known as ordinary are stored (none, `slack_attachment`, `me`, `system_auto_responder`), so a type that a later server adds is not. Nor is a message of any type that has what only burn-on-read ones have (`expire_at`, `read_duration`, recipients). Not stored: burn-on-read messages, not even that there was one; notices such as "joined the channel"; messages only I can see; pictures, files, cards and previews; reactions; drafts and unsent messages; the sign-in token, email address or anything else of the sign-in.

## Where, and what protects it
`<cache folder>/matterless/offline/<hash of the server address>/<my user id>/`: `index.bin` and one file per channel. The cache folder is the system's own (`~/Library/Caches`, `~/.cache`, `%LOCALAPPDATA%`), so it is not in roaming profiles, and most backups leave it out.

**The copy is encrypted** (`src/offline_key.rs`): each file is the 12 bytes of a random nonce, the text under AES-256-GCM, and the tag of 16 bytes. The folder of the server, that of the user and the file's name are authenticated with it, so a file in the place of another, or with one bit changed, does not open and is deleted. The key is 32 random bytes, one for all servers, in the OS keychain (service `matterless`, name `offline copy key`) and in memory, never in a file. It is made when the switch is turned on (and read back, since another running app may have saved one at that moment) and deleted when it is turned off; if that fails, again at each start with the switch off, as long as `offline.lock` is empty: one byte in it says that the key was deleted. (The file itself stays, or two running apps could each hold one of that name.) Without that file nothing is asked, so who never used the switch is never asked.

**No key, no copy:** with `MATTERLESS_NO_KEYCHAIN=1`, with `MATTERLESS_TOKEN_FILE=1`, or when the keychain fails or the user refuses, nothing is written or shown, and copies from before are deleted at the start. The app says so when the switch is turned on, and at a sign-in with **Stay signed in**. Until the keychain has answered, nothing is written either. The keychain is never asked on the window's thread.

What the encryption does not do: a program that the user runs may get the key from the keychain (on Linux and Windows without a question, on macOS if the user allows it), and can put back an older file of the same channel. The names of files and folders, their sizes and times are plain: a hash of the server's address, my user id, the ids of the channels. Folders are 0700 and files 0600 (on Windows the user profile's access list).

A file read back is taken for hostile: at most its size limit is read, unknown fields, too many entries, a bad id, another owner or another channel make it invalid, and texts and names go through the same readers as the server's. An invalid file is deleted and ignored. It holds no picture addresses and no buttons, and for a message shown from a copy nothing is fetched from other sites (no video, picture or X previews).

Before any work the folders above must be safe: the cache folder belongs to this user or root and nobody else may write to it (unless it is sticky, like `/tmp`), and `matterless` is a real folder of this user. If `matterless` is a link, or the cache folder is open to others, nothing is read, written or deleted there; the app says so when the switch is turned on, and at a sign-out if there is something it could not delete. A `matterless` folder of mine that others may write to is made owner-only.

**On Windows owners and access rights are not checked** (`mine` and `closed` in `src/offline_dir.rs` say yes to everything): only that these are folders and, from `matterless` down, not links. What keeps other users out is the access list that `%LOCALAPPDATA%` has by default: the user, administrators and the system. If somebody else can write to that folder, the app does not notice, and they can:
- **make the app's own clean-up delete files of the user elsewhere.** It lists a folder and then deletes what it found, one by one. If the folder is swapped for a junction meanwhile, the names are looked up behind the junction. Right before each deletion the app checks again that the folder is not a link (`remove_listed`), which makes that moment short; it does not close it;
- delete the copy, and put back older files of it.

They cannot read or forge messages without the key.

The copy is not refused on Windows all the same (decided 2026-12-28), because the installer puts the program itself into `%LOCALAPPDATA%\Programs\matterless`: who can write to all of `%LOCALAPPDATA%` can already replace the program. What remains is a cache folder that alone was opened to others, and a profile that was moved to a drive with looser rights. A real check of the owner and the access list is still to be made.

Then `offline`, the server's folder and the user's must each be a real folder that belongs to this user (Unix: the owner's id). A link in the place of one is unlinked, never followed. The files of the copy and `offline.lock` are opened without following a link (Windows: the link itself is opened, and refused) or waiting for a pipe, and what they are is asked of the open file; a lock that is no ordinary file means no copy, and the app says so when the switch is turned on. If a folder cannot be made owner-only, nothing is written.

## Rules
1. Nothing is written unless the switch is on, **Stay signed in** is on, and the keychain has given the key (not in the demo).
2. One folder per server and user id, with both inside each file. The copy shown without a connection is that of the user who signed in last on that server (`offline_user` in the settings); signing in as somebody else deletes the other's. The id is in the settings only while copies are kept.
3. **Deleted or burned:** out of every file as soon as the event is handled. **Edited:** the text is replaced. If the event was missed: when a channel is loaded again, its file holds only what was loaded in this session. In the threads kept from before, a reply that should be among the loaded messages and is not goes; a thread goes as a whole when its first message is missing so, counts fewer replies than it did, or was changed since (the server marks it when a reply is edited, deleted or added). Messages in kept threads take the text that was loaded.
4. **Left, removed, archived:** the file goes with the event, whichever team is open, and the channel is not written again until the server's list has it; it also goes when the list of my channels (the open team's, or that of all teams, read at sign-in and after a reconnect) no longer has the channel or I am no longer in its team. A server that is not on screen tells of these through its own live connection (`src/servers_live.rs`: removed from a channel, a channel archived, a team left or deleted), and the channel leaves that account's files; while the keychain has not answered, all of them go instead.
5. Signing out (also when the server ends the session, or refuses the saved one, also on a server that is not on screen) deletes this account's copies. So do removing a server and signing in to another one in its place. Switching servers keeps them. So does a start that finds no saved sign-in. What a crash or a failed deletion left, half-written files too, is deleted at the next start: the settings then name nobody whose copy may stay.
   **A session that was ended while this computer had no connection** cannot say so. Its copy is deleted when the app next reaches the server and learns of it, or 14 days after the server last answered for the account: at a start, at each failed try to connect, and before a copy is shown. The app does this: as long as it is not started, the files stay. Until then whoever can open this user account on the computer can read it. A server in the list that is not opened for 14 days loses its copy as well.
6. A copy never notifies, counts as unread or marks anything as read. Its messages cannot be edited here. They are not saved again.
7. Real messages replace the copy as a whole; the view stays where it is if its first message is among them.
8. Writing is done on the app's own pool, at most every 5 seconds for the open channel, in order; at a switch of servers what waits is done on a thread of its own, and at quit before the process ends. Ids of deleted messages and of lost channels are kept over a switch, so none is shown from a file that is not done yet. Reading is one bounded file at the click that opens the channel, and waits for no work in the background. Signing out and switching off wait for one file at most. Before the account of the session is confirmed nothing is written. Nothing is read before the first frame, or per frame.
9. Of several running apps of one user only the first writes, tidies or shows copies; a second one leaves them alone at its sign-in, but signing out or switching off in it deletes them. The first holds `matterless/offline.lock` in the cache folder until it ends. (Windows and Linux have one app per user anyway, unless its own lock fails; macOS does not stop a second one started by hand.)

10. What the server says while there is no key yet (deleted messages, lost channels, lists) waits, and is applied when the key is there. If the app quits or the keychain refuses with something waiting, or 5000 changes (or 100 lists) wait, that account's folder is deleted.
11. Lost channels are only noted when the event comes; one job takes all of them out. At 5000 the account's folder is deleted, and nothing is written until the server's next list.

## Starting without a connection
If the saved sign-in cannot be tried because the server is unreachable (not: refused), and there is a copy, the session starts anyway with the unverified token. It behaves like a session whose connection dropped: the live connection is tried again by itself, commands fail in their usual ways, and a server that answers "session over" twice ends it. Once the connection is up the account is read as at a sign-in. If it is not the copy's user, everything shown is dropped.

## Known limits
- A channel's file that can be neither changed nor deleted (on Windows, while another program has it open) may still hold a deleted message. The account's list is deleted then, with all else that can be, so none of it is shown; the file goes with the next write, look or start that can delete it. The exception: if the list cannot be deleted either (a program holds the whole folder), the old list and file are valid again when that program lets go, and the deleted message can show until its channel is loaded again.
- On Windows a hard link planted as `offline.lock` counts as an ordinary file, and the file it leads to is emptied, or cut to one byte. That needs somebody who can write to the folder. On Unix a file with a second name is refused, so a cache folder that was copied with hard links (`cp -al`) keeps nothing until `offline.lock` is deleted (the app says so when the switch is turned on). While another app holds the lock, a second name does not take it away from that app.
- A message deleted or edited while this app was not connected to its server, or while another server was on screen, stays in the copy of a channel until that channel is loaded again, or its copy is evicted.
- A channel or team lost while the live connection of a server that is not on screen was down (or while the app was not running) stays in the copy until that server is on screen and connected again and its lists are read.
- A reply that was deleted or edited unnoticed stays, in its old text, if neither it nor its thread's first message is among the messages loaded (a thread that began long ago): until the thread is opened again, five others of the channel are, or the copy ends.
- After a reload only what was loaded since is in the copy: often the last 60 messages, not 200.
- With the list scrolled to its very top the view can move by a few rows when older messages arrive above it, as with **Load earlier messages** (`mtl-8ye9`).
- If the cache folder moves between two runs (`XDG_CACHE_HOME` was changed), the copy in the old one is neither shown nor deleted: the app does not know where it was.
- Files that were deleted can be recovered from an unencrypted disk, as with any file, but not read without the key. After a sign-out the key is still in the keychain, and opens any older copy of the files (a backup, a synced folder); turning the switch off deletes it.
- A lost disk or a full backup usually has the keychain too: then the copy is as safe as the login password, or the keyring's, which may be empty on Linux.
- If the system empties the cache folder, `offline.lock` included, a deletion of the key that failed is not tried again.
- Two apps that make the key at the same moment can still end with different ones, if one saves after the other has read back: the next start deletes what does not open.
- A server that neither answers nor refuses takes about 10 seconds to count as unreachable.

## Tests
`src/offline.rs` (with `src/offline_dir.rs`, the checks of its folders and the lock), `src/offline_key.rs`, `src/offline_ui.rs`, and against the test server `src/testserver/offline.rs`.
