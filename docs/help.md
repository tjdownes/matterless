# matterless user guide

How to use matterless 0.5.0. Settings marked **(account)** live on your Mattermost server; everything else is stored on this computer. Features that need macOS are marked.

## Contents

- **Getting started**
  - [Signing in](#signing-in)
  - [Running as a Mac app](#running-as-a-mac-app)
  - [Where you left off](#where-you-left-off)
  - [Finding your way around](#finding-your-way-around)
  - [The window](#the-window)
  - [Keyboard shortcuts](#keyboard-shortcuts)
  - [Quick switcher](#quick-switcher)
- **Reading**
  - [Unread messages](#unread-messages)
  - [Formatted messages](#formatted-messages)
  - [Message formatting](#message-formatting)
  - [Odd links and hostile text](#odd-links-and-hostile-text)
  - [Emoji names](#emoji-names)
  - [Earlier messages](#earlier-messages)
  - [Threads](#threads)
  - [Threads you follow](#threads-you-follow)
  - [Links to messages](#links-to-messages)
  - [Attachments and pictures](#attachments-and-pictures)
  - [Animated pictures](#animated-pictures)
  - [Profile pictures](#profile-pictures)
  - [Playing videos](#playing-videos)
  - [Video previews](#video-previews)
  - [Saving and opening files](#saving-and-opening-files)
  - [The connection banner](#the-connection-banner)
- **Writing**
  - [Sending messages](#sending-messages)
  - [Drafts](#drafts)
  - [Sending files](#sending-files)
  - [Autocomplete: mentions, channels, emoji and commands](#autocomplete-mentions-channels-emoji-and-commands)
  - [Slash commands](#slash-commands)
  - [Editing and deleting your messages](#editing-and-deleting-your-messages)
  - [Reactions](#reactions)
  - [The message bar](#the-message-bar)
- **Channels, teams and people**
  - [Channels](#channels)
  - [Channel details and members](#channel-details-and-members)
  - [Favorites and muting](#favorites-and-muting)
  - [Sidebar categories](#sidebar-categories)
  - [Teams](#teams)
  - [Direct and group messages](#direct-and-group-messages)
  - [Profiles](#profiles)
  - [Presence dots](#presence-dots)
  - [Typing indicators](#typing-indicators)
  - [Pinned and saved messages](#pinned-and-saved-messages)
  - [Searching messages](#searching-messages)
- **Settings, notifications and access**
  - [Notifications](#notifications)
  - [Accessibility](#accessibility)
  - [Admin console](#admin-console)
- **Reference**
  - [The channel's top bar and the sidebar's bottom](#the-channels-top-bar-and-the-sidebars-bottom)
  - [About, the logo and the licence](#about-the-logo-and-the-licence)
  - [Updates](#updates)
  - [Not supported yet](#not-supported-yet)
  - [Troubleshooting](#troubleshooting)

## Signing in

1. Enter your server address, for example `chat.example.com`. If you leave out `https://`, it is added. Only secure (`https://`) addresses are accepted; plain `http://` works only for `localhost`. The address cannot contain a login, a `?query` or a `#fragment`.
2. Enter your username or email and your password.
3. If your account uses multi-factor authentication, enter the current 6-digit code. Codes expire in about 30 seconds, so type it last.
4. Click **Log in**, or press Enter.

### Single sign-on accounts: personal access tokens

If your account signs in with Google, GitLab or SAML it has no password. Click **Use a personal access token instead**, and enter the server and a token. To make one, open Mattermost in a browser: **Profile > Security > Personal Access Tokens > Create Token** (if you do not see it, your administrator has not turned tokens on). Copy the token when it is shown; Mattermost shows it only once.

- The token is masked and, with **Stay signed in**, kept in your system keychain (or in the development session file) like a session. It is never written to the settings file.
- **Sign out** removes the token from this computer only. It does **not** revoke the token on the server, because the token belongs to your account; revoke it in the same Mattermost settings page if you no longer want it to work.
- The next launch opens in token mode and signs in automatically. Tokens do not expire; if one is rejected the app says so and keeps it until you enter a new one.
- The keychain keeps one sign-in per server: logging in with a password (or without "Stay signed in") replaces or removes a saved token.

### Certificates

matterless trusts the same certificates your computer does, for both normal requests and live updates. A server whose certificate was signed by your company's own authority works as long as that authority is installed on this computer (on a Mac: Keychain Access, set to "Always Trust"). There is deliberately no option to ignore certificate errors: if the server's certificate is expired, self-signed or for a different name, the connection is refused and you should ask whoever runs the server.

### Development mode: keep the sign-in in a file

Starting the app with `MATTERLESS_TOKEN_FILE=1` stores the sign-in in `session.json` in the settings folder (owner-only permissions) instead of the keychain, so a rebuilt development binary never triggers a keychain prompt. The file holds a live session token, so treat it like a password: only for development, because any program running as you can read it, which the keychain would not allow. **Sign out** removes the token from it; or delete `session.json` yourself (in `~/Library/Application Support/matterless/` on a Mac), and delete it when you stop using the variable. A damaged `session.json` is reported, not overwritten. It is off unless you set the variable, and nothing in the app can turn it on. In this project folder a git-ignored `.cargo/config.toml` can set it for every `cargo run`.

### Staying signed in

**Stay signed in on this computer** is on by default. It saves your server and username, plus a session token in your system keychain (or, in development mode, the session file). Next time you open matterless it signs you in without asking: a short "Signing in to <server>…" screen shows instead of the login form (after 3 seconds a **Use a different account** link lets you give up and see the form). If the server rejects the sign-in, or cannot be reached, you get the login form with the reason; an unreachable server keeps your saved sign-in.

- Your password and MFA code are never saved.
- Untick the box before logging in to be asked every time.
- Logging in to a different server removes the saved sign-in for the previous one.
- If the keychain or the settings file cannot be written, the app tells you in a red line instead of failing silently.
- If your session has expired, you will see "Your session expired. Please log in again." with your server and username filled in.
- Closing the app without signing out does not end the session on the server; it stays valid until it expires, so use **Sign out** on a shared computer. **Sign out** (the arrow at the bottom of the sidebar) removes the saved token and asks the server to end the session. If you are offline at that moment the server session stays valid until it expires on its own.

On a Mac, the first time you may be asked whether matterless can use the keychain. Choose **Always Allow**.

## Running as a Mac app

From the source folder, `tools/bundle-macos.sh` builds `target/bundle/matterless.app`. Drag it to Applications if you like. Built on your own Mac it opens normally (it is signed only for that Mac; copied to another Mac, macOS blocks it until you allow it in System Settings, Privacy & Security, Open Anyway). The first start may ask to allow keychain access to your saved sign-in: choose **Always Allow** (it may ask again after you rebuild; if you decline, you just sign in again). To build it you need FFmpeg from Homebrew (`brew install ffmpeg`, Apple silicon); the app then carries its own copy of the FFmpeg libraries, and video previews work on a Mac that is at least as new as the one that built it (the libraries are built for that macOS version; everything else works on macOS 11 and later). Desktop notifications still appear under macOS's generic sender.

## Where you left off

When you start the app, it opens the team and channel you were in when you last used it (if you are still in it; otherwise the team's default channel, town-square). Switching to another team opens the channel you last had there. Only the team and channel ids are remembered, in the settings file (`config.json`, readable only by you); unsent text is kept there too (see Drafts); messages are not. The ids stay there after you sign out; delete `config.json` in the matterless settings folder to forget them (you will also have to enter the server address again).

## Finding your way around

- **Team rail** (far left): one square per team, in the order of your Mattermost `teams_order` setting (read only; teams not in it follow alphabetically). Click one to switch; hover for the team's full name. A team that has an icon picture on the server shows it (initials otherwise, or when the picture cannot be read; a changed icon is loaded again). Other teams show a red number (mentions waiting, `99+` above 99) or a white dot (unread messages only); the counts are read when you sign in, after a reconnect, every 60 seconds, and a few seconds after a message arrives in a channel of another team. Right-click a team for **Team settings** (admins) and **Leave team…** (see "Teams"). The **+** under the teams opens **Create a team** and **Join another team**. The team name at the top of the sidebar is a button too: it opens the team menu (see "Teams").
- **+ menu**: a **+** button between the team name and **About** (Tab reaches it; Enter or Space opens it) opens **Create new channel**, **Browse channels** (Cmd+Shift+L), **Open a direct message** (Cmd+Shift+K), **Create new category** (only while sidebar categories are on) and **Invite people** (opens the same window as the team menu's Invite people). The **Add Channels** row at the end of the *Channels* section opens the first three. A long team name is cut with an ellipsis.
- **Top buttons**: under the team name, five small icons: a funnel (**Filter by unread**, Cmd+Shift+U), a magnifier (Jump to…), two speech bubbles (Threads, with a pill for the unread count, 99+ above 99), a compass (Browse channels) and a bookmark (Saved messages). Hover one for its name and keys; the one whose window is open is tinted. Tab reaches them in that order. Turn on **Show text labels on the top buttons** in Settings (Sidebar) to see a word under each icon.
- **Sidebar**: *Unreads* (when there are any), *Channels* and *Direct messages*. In front of each name: a globe (public channel), a lock (private), a box (archived), a round badge with a number (group message: how many other people), or the person's round picture with a presence dot (direct message). Turn **Show profile pictures and icons in the sidebar** off in Settings (Sidebar) for the plain list, where a ring means a private channel.
- **Message pane**: the open channel's messages, oldest at the top. Messages from the same person within five minutes are grouped.

System notices (people joining or leaving, renames, header changes) are hidden.

## The window

Every window that opens over the app (Settings, Browse channels, Details, Direct Messages, confirmations, ...) looks and works the same: a title at the top left, an **x** at the top right that closes it (so does **Esc**), the actions in a bar at the bottom right with the main one last (a red one for anything that deletes, leaves or archives), and a fixed size, so a window never jumps when its content changes. Long content scrolls inside it. Press **Esc** to cancel; **Enter** never confirms a destructive action.

matterless remembers the size and position of its window between runs (only that; nothing about your account or messages is stored this way). To forget it, quit the app and delete the file `app.ron` in the matterless data folder (on a Mac: `~/Library/Application Support/matterless/app.ron`). Delete only that file: the same folder also holds your saved server and sign-in (`config.json`, `session.json`).

## Keyboard shortcuts

- **Cmd+K** (Ctrl+K): jump to a channel or person.
- **Cmd+1 to Cmd+9** (Ctrl+1 to Ctrl+9): switch to the 1st to 9th team on the rail (not while a window is open).
- **Cmd+Shift+F** (Ctrl+Shift+F): search messages.
- **Cmd+Shift+S** (Ctrl+Shift+S): your saved messages.
- **Cmd+Shift+U** (Ctrl+Shift+U): filter the sidebar by unread (the funnel at the top; press again to turn it off). Only unread channels and the open one are listed, sections with nothing left are hidden, and "No unread channels" shows when none is. It is not saved: it is off again after a restart or a sign-out. Alt+Up / Alt+Down still step through the whole list. Unreads first is the existing setting **Group unread channels separately** (Settings > Sidebar); it does not apply while server categories are on.
- **Alt+Up / Alt+Down**: previous / next channel (channels by name, then direct messages by name). These keys also move the cursor by paragraph in the message box on a Mac; the app takes them first.
- **Alt+Shift+Up / Alt+Shift+Down**: previous / next channel with unread messages.
- **Up** in an empty message box: edit your last message in this channel (a message that only has an attachment cannot be edited this way).
- **Cmd+,** (Ctrl+,): Settings. **Cmd+/** (Ctrl+/): the same window on its **Keyboard shortcuts** tab.
- **Cmd+Shift+L** (Ctrl+Shift+L): browse and create channels.
- **Cmd+Shift+K** (Ctrl+Shift+K): start a direct or group message. On Windows and Linux Ctrl+Shift+K is also the message box's link button, so there it works only while no text box has the focus.
- **Enter** sends, **Shift+Enter** is a new line, **Esc** closes windows and cancels an edit.
- **Tab** / **Shift+Tab** move between buttons; **Space** or **Enter** presses the focused one. Tab onto a message to show its action bar; the bar's buttons are the next stops.

## Quick switcher

Press **Cmd+K** (Ctrl+K on Windows and Linux), or click the magnifier at the top of the sidebar (**Jump to…**).

- Type part of a name to filter channels and direct messages.
- Type two or more letters to also search for people you have not messaged yet; choosing one opens a direct message.
- **Up/Down** moves, **Enter** opens, **Esc** closes.

## Unread messages

Channels and direct messages with new messages move into **Unreads** and appear brighter. A teal number means you were mentioned, or it is a direct message. The count comes from the server when the app loads. For messages that arrive while it is open, the app counts a whole-word `@yourname` (not `@channel`, `@here` or keywords) and any direct message. Opening a channel marks it read, on the server as well. If there were unread messages, a **New messages** line shows before the first one you had not seen (not your own, not notices) and the list starts there; **Jump to latest** takes you to the bottom. The line stays until you switch channel. If you have not loaded far enough back to reach the first unread message, the line is above the oldest loaded one.

To keep a message for later, hover it, open **More actions** and choose **Mark as unread**: that message and all newer ones become unread, the channel shows its unread badge and the line moves to that message, and it stays unread while you keep it open (new messages do not mark it read). Leave it and open it again to see the line (it goes before the first message of someone else after that point, so it can be missing if everything after is yours). Marking unread in another app or device shows up here live.

## Formatted messages

Messages are shown formatted: `**bold**`, `*italic*`, `` `code` ``, code blocks, lists, quotes, headings and links. `:smile:`-style emoji names turn into emoji. They are drawn in color using the emoji font your computer already has (Apple Color Emoji on a Mac, Segoe UI Emoji on Windows, Noto Color Emoji on Linux); the app bundles no emoji artwork. If the computer has no color emoji font they may show as empty boxes. Some symbols that also exist as ordinary text characters (for example ❤ ⚠ ★ ✓ → © ™) stay flat, because the regular fonts claim them first, and the very first emoji you see can take a fraction of a second while the system font is located. Flags, skin tones and "joined" emoji (such as families) are combined into a single emoji by the text engine. A name right after a `(`, `/` or a letter is left as typed, so links and times are never changed.

- **Bold** is drawn brighter rather than heavier, because the app uses one font weight.
- **Links** open in your browser, only for `http://` and `https://` addresses. Hover over a link to see where it really goes before you click; links to files, programs or anything else are ignored.
- **Images** in the text of a message appear as links; the app does not load them by itself. The exceptions are the thumbnail of a YouTube card (below) and, when your server has no image proxy, link-preview pictures, which load straight from their sites unless you turn that off (see Link previews below and **Settings, Display**).
- **YouTube links** get a card under the message (at most 2 per message): the video's title when your server's preview has it, and a thumbnail with a play button. Playing it (**Play here**) opens YouTube's embedded player (`youtube-nocookie.com`) in a web view; that page and the scripts, pictures and video it loads come from YouTube and Google hosts (`youtube.com`, `googlevideo.com`, `ytimg.com`, `gstatic.com`, `www.google.com`, which may include Google's ads and telemetry), and a fixed `Referer` is sent with the request. Those hosts see your address. Nothing is contacted until you click Play. The thumbnail is fetched by *your server* through its image proxy; if the proxy cannot give it, the app loads it straight from YouTube's image host (`i.ytimg.com`), which then sees your address. That happens only for YouTube cards, and only for that one host. If neither works the card keeps a plain black picture and the play button. A click plays the video in place (the player shows its own picture), with **Larger**, **Open in browser** and **Stop** under it.
- **Link previews**: for a link in a message, your server may have fetched a preview (title, description, a picture). The app shows it as a small card under the message: site name, title (a link, opened in your browser like any other), and a few lines of plain text (cleaned, cut short; never formatted). At most 3 previews per message. A linked picture, and the picture of a card, show a **Load preview image** button: nothing is fetched until you click it. If your server cannot fetch the picture, its place stays with a short message and **Try again** (and a **Load directly from <site>** button, see YouTube links). A server whose image proxy is switched off answers with a redirect to the original address; the app never follows it, and offers the direct load instead. The picture is then fetched by *your server* through its own image proxy (`/api/v4/image`), so the other website sees your server and not you. If your server has no image proxy, or the picture is too big (over 8 MB or 4096 pixels) or not PNG, JPEG or WebP, the card stays without a picture. Your choice is kept until you sign out. A link to another message shows a small quote (who, which channel, first line). Bot attachments (colored cards from integrations) are not shown yet. **If your server has no image proxy** (the setting the official web app reads, `HasImageProxy`), the app does what that web app does: link pictures load straight from their sites without a click, and those sites see your address (public `https` sites only: no IP addresses, no local names, port 443, no redirects, no sign-in token sent; at most 3 at a time, 8 seconds each, on their own threads). Turn **Load link pictures straight from their sites when my server has no image proxy** off in Settings (Display) and each picture waits for a click instead.

## Message formatting

Supported, as in Mattermost: headings (`#`), **bold**, *italic*, ~~strikethrough~~, `inline code`, fenced code blocks (the first word after the opening fence is the language; Rust, Python and TOML get colored keywords, other languages are plain), quotes (`>`), bulleted, numbered and task lists (`- [ ]`, `- [x]`; the boxes are display only), tables (`| a | b |` with a `---` row), horizontal rules (`---`) and web addresses (linked). Every code block has a copy button in its corner.

- **Show more / Show less**: a message longer than 700 characters or 15 lines is folded; click Show more to read it all. It stays open until you quit.
- Quotes or lists nested more than 12 deep, tables with more than 300 cells or 20 columns, and messages over 8000 characters are shown as plain text (so one message cannot slow the window down).

## Odd links and hostile text

`@name` of a person the app knows, and `@channel`, `@all` and `@here`, are drawn as links in a message; a mention of you is bold. Click a name to open the person's card. `~channel-name` of a channel you are in is a link that opens that channel (Mattermost writes channels with `~`; a `#` makes a hashtag there, so matterless inserts `~` too) (a channel you have not joined is left as plain text: browse channels to join it). Nothing inside code is changed.

Names and messages from other people can hide characters that change how text reads (a right-to-left override that makes `report-fdp.exe` look like `report-exe.pdf`, or invisible characters that make two different names look the same). matterless removes them before showing names, channel names and messages. The text of a message is shown with the marks that scripts need kept (Hebrew and Arabic direction marks, the Thai and Khmer zero-width space, Persian and Hindi joiners) and only the dangerous characters removed; the message itself is not changed, so editing or copying it gives the text as stored. In names every invisible character is removed, and a joiner stays only inside an emoji (families, flags). Private-use characters are not filtered.

If a link shows an address but goes to another site (`[google.com](https://evil.example)`), matterless asks first: it shows what the link says and the site it really opens, and opens it only if you choose **Open anyway**. The same question can appear for a harmless link whose text happens to look like an address (a file name such as `notes.md`). Ordinary links open as before; only web links (`http`, `https`) ever open.

## Emoji names

Emoji can be written as `:name:` using either the short GitHub-style name (`:rofl:`) or the full Unicode name that Mattermost uses (`:rolling_on_the_floor_laughing:`). Custom emoji of your server show as pictures in reaction chips and the picker, and as `:name:` text in messages. Choosing an emoji from a list sends Mattermost's own name for it. Skin-tone variants are not offered yet. A message made only of emoji (up to 27, nothing else, no attached file) is shown large, and server emoji in such a message show as pictures.

## Earlier messages

A channel opens with its newest 60 messages. If there may be more, **Load earlier messages** appears above the oldest one; each click adds the 60 before it. The new messages appear above; scroll up to read them. The button disappears when there is nothing earlier. (Right at the start of a long history, one click may find nothing.) Once you have loaded earlier messages, they stay in the list while the channel is open, about 3 000 messages; after that the button is replaced by a note, and opening the channel again starts from the latest. When you send a message (or a thread reply) the list scrolls to the bottom so you see it, even if you were reading further up; other people's new messages do not move you unless you are already at the bottom.

A thread opens with its first post and (at most) its newest 999 replies. If it is longer, **Load earlier replies** appears at the top of the thread panel; each click keeps 1 000 more. A thread of over about 10 000 replies shows a note instead: its newest replies could not be loaded.

## Threads

A message with replies shows **N replies** under it. Click that, or hover over any message and click the reply arrow, to open the thread in a panel on the right. The panel shows the original message and every reply, with a reply box at the bottom (Enter sends, Shift+Enter is a new line). New replies appear live. Close it with the **x**, or by switching channel; an unsent reply is kept for next time you open that thread. If the thread cannot be loaded, the panel says so, and it refreshes after a reconnect.

Replies are shown in their thread, not in the channel, so the channel stays readable. If a reply belongs to a thread that started above the messages the app has loaded, it still appears in the channel, marked **Reply in a thread**, so you don't miss it.

## Threads you follow

Click **Threads** at the top of the sidebar (it shows how many threads have unread replies) to list the threads you follow in this team, newest reply first: who started it, the channel, the number of replies, the time of the last reply and the start of the first message; a dot marks unread replies. Click a thread to open its channel and the thread panel. **Unfollow** (on a row, or in the thread panel, where it becomes **Follow** again) stops following it. **Mark all read** clears the unread marks; opening a thread with unread replies marks it read. **Refresh** reads the list again, **Load more** shows older threads (up to 200). **Esc** closes the window.

This needs "collapsed reply threads" on the server. If it is off, the window says "Your server does not use collapsed reply threads" and nothing else changes. Replies are still shown in the thread panel and under their first message either way.

## Links to messages

Hover a message, click **More actions** (the three dots) and choose **Copy link**: it copies `https://your-server/team-name/pl/<message id>`, the same link the web app gives. A link like that, or a channel link (`https://your-server/team-name/channels/<channel name>`), that appears in a message and points at the server you are signed in to opens inside matterless instead of the browser. Only the exact server address counts (same `https` or `http`, same host and port, no login in the address, no look-alike host); every other link behaves as before and only `http` and `https` links open at all. `mattermost://your-server/team-name/channels/<name>` and `mattermost://your-server/team-name/pl/<id>` links work the same way, for your server only; one for another host is not opened and the status line says so. On a Mac, the `matterless.app` bundle also takes `mattermost://` links from outside the app (a browser, another app): the window comes forward and opens the channel or message, once you are signed in (a link opened before that waits; only the newest one is kept), and only for the server you are signed in to. The official Mattermost Desktop uses the same scheme, and macOS keeps one default per scheme: if links still go to the other app, use `open -a matterless 'mattermost://…'`, or set the default with a tool such as `duti -s io.github.tjdownes.matterless mattermost`. To undo this, set another default the same way or delete the app. A build started with `cargo run` is not a bundle and does not take these links.

Opening a message link (and clicking a search result, a pinned message or a saved message) opens the channel, loads earlier messages until the message is there (up to about 1800 messages back), scrolls to it and marks it for a few seconds. A reply is shown under its thread's first message, with the thread panel open. If the server refuses (you may not read that channel) its reason is shown. The message must be in a channel in your list for the current team: a link to another team, or to a public channel you have not joined, shows a notice instead (switch team, or join the channel from **Browse channels**, and click again). If you click elsewhere while it is loading, the jump is dropped.

## Attachments and pictures

Pictures attached to a message are shown under it, scaled to fit (space is reserved straight away, with a "Loading picture…" box until the image arrives). Click a picture to see it larger; **Esc** or a click outside closes it. Videos up to 16 MB show a poster frame (taken near the start) with a play badge and the length; click one to play it (see Playing videos). Other attachments (documents, archives, larger videos) are listed as a plain line such as `File: report.pdf (1.2 MB)`; each has **Save** (and **Open** for safe types), see Saving and opening files. (See Sending files for uploads.)

Pictures are fetched only from your own server, with your sign-in, and only for pictures that are actually visible (scrolling away stops requests that have not been sent yet; one that is already downloading finishes). They must be PNG, JPEG or WebP, at most 8 MB and 4096 pixels a side (a WebP at most about 2800, because of the memory budget), and are shrunk to at most 1024 pixels. Anything else, or a failed load, falls back to the file line. The app keeps at most 16 decoded pictures in memory (pictures on screen are never dropped). Pictures that are only linked inside message text are never loaded automatically; they stay links.

## Animated pictures

GIF attachments play in the message list and in the larger view. matterless fetches the original file (at most 8 MB), plays at most the first 150 frames, and shrinks the frames as it reads them so they take at most about 32 MB together: each frame is first cut to 480 pixels on its longer side, and when the GIF passes 36 frames, and again at 74, all frames so far are shrunk further (to about 336, then 236 pixels at 150 frames), then a last shrink fits the final count; a long animation is therefore softer than a short one; the larger view shows the same shrunk frames, a little softer than a still. A GIF that is too big or damaged is shown as the server's still preview instead, and only a few animations are kept decoded at once.

## Profile pictures

People's profile pictures appear next to their messages, in threads and at the bottom of the sidebar. Until a picture arrives, or if it cannot be loaded, you see coloured initials instead. Pictures are fetched only from your own server, with your sign-in, at most 1 MB each, and only PNG or JPEG; anything else (or anything that claims to be enormous) is ignored and the initials stay. A picture is tried twice (once more after a second if the network hiccupped) and then left as initials until you sign in again; a changed picture also shows up the next time you sign in. Wide or tall pictures are cropped to a square.

## Playing videos

Click a video (its poster) to open the player over the window. Controls under the picture: play / pause (**Space**, or a click on the picture), back and forward 10 seconds, the time, a speaker button to mute and a volume slider, and full screen (or double-click the picture; **Esc** leaves full screen first and then closes the player). **Space** plays or pauses, the bar underneath seeks (click, or drag: while you drag it shows the nearest keyframes, and it jumps to the exact spot when you let go), **Left/Right** skip 5 seconds, **Mute** and the slider set the volume (kept until you quit), and **Esc**, the round button on the picture's corner or a click outside closes it and stops everything. Only one video plays at a time, and changing channel or team closes the player. Sound goes to the default output device; if there is none (or it fails) the video plays silently and says why under the picture. The player downloads the whole video again unless it was just fetched for its poster (the last two are kept in memory). Decoding runs in the same sandboxed `video-helper` as the poster frames, now with sound and a pause/seek channel; it is stopped if it says nothing for 15 seconds while it should, if it uses more than 1.5 GB, or when you close the player. Known limits: the picture is decoded at up to 960x540 and enlarged to fit; HDR video is shown without tone mapping (washed out); a file that stores its sound and picture many seconds apart stops with a message instead of playing; if the sound ends before the picture, the picture carries on without it.

## Video previews

To show a video's poster frame, matterless downloads the whole file automatically (at most 16 MB; larger videos stay file lines) as soon as the message is on screen and decodes one frame in a separate helper program, `video-helper`, which runs in a macOS sandbox with no access to your files or the network, one helper per video, with a 20 second limit and a memory limit (the helper is stopped above 1.5 GB). If the helper is not installed next to the app, or the video is damaged, too big or in an unsupported format (allowed: MP4/MOV/WebM/MKV with H.264, HEVC, VP8, VP9 or AV1), you just see the plain file line. To build the helper (needs FFmpeg, for example `brew install ffmpeg`): `export PKG_CONFIG_PATH=/opt/homebrew/opt/ffmpeg/lib/pkgconfig; cargo build -p video-helper`. Video previews work on macOS only for now.

## Saving and opening files

Every attachment has a **Save** button (pictures and videos: right-click, or the buttons in the larger picture view). Nothing is downloaded until you click. The file goes to your **Downloads** folder; a name that is taken gets ` (1)`, ` (2)` and so on, so nothing is ever overwritten. The name from the server is cleaned first: only the last path part is kept, hidden and reordering characters, leading dots and Windows device names (such as `CON`) are removed, and the name is cut to 120 characters (the extension stays). Files are saved as plain read-write documents, never executable, at most 100 MB. A line above the message box says "Saving…", then where the file went, with **Show in Finder**.

**Open** saves the file to a private temporary folder and opens it with the program your system uses for it, but only for pictures, PDF, plain text, audio, video and the modern Office formats (`.docx`, `.xlsx`, `.pptx`). Older Office and OpenDocument files, RTF, CSV, Pages and Numbers only have **Save**. Programs, scripts, app bundles, disk images, installers, shortcuts, web pages, SVG and documents with macros (for example `.app`, `.command`, `.sh`, `.exe`, `.dmg`, `.pkg`, `.jar`, `.scpt`, `.docm`, `.html`) are never opened by matterless: they only have **Save**, with a warning. The decision looks at the file's name, not at the type the sender claims; for Office files and PDF the start of the content must also fit the name (an old binary Word file called `x.docx` is refused, you can still Save it). The temporary folder is deleted when you sign out and when you quit (leftovers of a crash older than an hour are removed at the next start). On macOS, saved files (and the temporary copy that Open makes) carry the download (quarantine) flag, set with `/usr/bin/xattr`, so Gatekeeper checks a saved program or disk image when you open it later; the flag is set on the temporary file before it gets its final name. If setting it fails, **Open** is refused (the status line says so; **Save** still works, and says the file could not be marked), so still only save such files from people you trust.

The **Files** button in a channel's top bar lists the files shared in that channel, newest first, with a picture for images, size, who shared it and when, and **Save** and **Open** for each; **Load more** shows older ones (up to 500). It uses the server's file search; a server that does not support it shows its reason, with a **Retry** button. There is no save-as dialog: files always go to Downloads.

## The connection banner

If the live connection drops (your laptop slept, Wi-Fi changed, the server restarted), after three failed reconnect attempts in a row (a few seconds of trying) an amber banner appears at the top: "Connection lost, retrying…". It goes away on its own when the connection is back, and the open channel and unread counts refresh. While it shows, new messages from others will not appear, and a message you send may fail if you are offline; if it does, your text is put back in the box.

## Sending messages

Type in the box at the bottom and press **Enter** (or click **Send**). Press **Shift+Enter** for a new line. Unsent text is kept separately for each channel, so switching channels does not lose or move it. If a message cannot be sent, your text is put back in the channel it was written in and the reason is shown in red.

## Drafts

Text you type in a channel's message box, or in a thread's reply box, is kept when you switch channel or close the thread, and also when you quit: it is there again when you come back. It is cleared when you send. The **Drafts (n)** entry at the top of the sidebar list (shown while you have unsent channel messages) unfolds to a list of them: click one to open its channel with the text back in the box, or the small **x** to delete the draft; it is kept on this computer only and thread reply drafts are not in the list. The **Recent mentions** entry above it searches the server for `@your-username` (your name on the server; it does not touch your recent searches or an open search). A channel that has an unsent message shows a small **Draft** at the right of its sidebar row (not the open channel, and not for thread replies). Drafts are saved in the settings file (`config.json`, readable only by you), at most 50 of them, each cut at 16,000 characters; when there are more the oldest are dropped. They are only restored for the same server and account that wrote them. **Sign out** deletes them from the disk; if the server ends your session by itself they are kept for when you sign in again. Turn **Keep drafts between runs** off in Settings (Display) to never write them (and delete what was saved); they are also not written when **Stay signed in** is off. Drafts that were not touched for 30 days are not restored. Your last 10 search texts (the chips under the search box) are kept in the same file, for the same server and account only, deleted by **Sign out** and **Clear**, and not written to the disk when drafts are not kept (they then live only until you quit). Drafts are text only: attachments waiting to be sent are not kept across a restart.

## Sending files

There are three ways to add files: drag them from Finder onto the window, click the **paperclip** icon in the message box (the system's file picker opens; pick one or several), or paste with **Cmd+V**: files copied in Finder (macOS only) are attached, and win over any text on the clipboard (their names are not typed); a picture is attached when the clipboard holds a picture and no text (a screenshot copied to the clipboard, for example; **Ctrl+V** on Windows and Linux). **Each file uploads at once, as soon as you add it** (like the web app), so you can see it is done before you send. A file shows as a small card above the text: a picture shows a thumbnail (up to 96 pixels; pictures over 24 MB show a file icon instead), other files a file icon and their type; the card says **Waiting…** (at most 3 files upload at once, the rest queue), then **Uploading…** with a spinner and a moving bar (the exact percentage is not known), then the size once it is on the server, or **Failed. Click to retry** (hover for the reason; an upload whose thread is lost is marked failed as "timed out" after 11 minutes). In the narrow thread panel the cards are one line high, and many cards scroll instead of squeezing the messages. One box may hold at most 200 MB of waiting files and all boxes together 1 GB; the file that would pass a limit is refused with a note. Click the small **x** on a card to remove it. **Send** (the round button, or Enter) is grey while a file is still uploading; press Enter anyway and a note says to wait, which goes away by itself. A message with a failed file waits until you retry or remove it. Removing a card after the upload finished leaves the file on the server unattached (Mattermost cleans these up; the app does not delete it). A pasted picture is saved as `image-<date>-<time>.png` in a private folder of the app's cache and deleted once it is uploaded, when you remove its card, when you sign out, or, if you quit before, at a later start once it is a day old. A picture over 32 million pixels, or one that is over 50 MB as a PNG, is refused. Dropped files go to the channel's box; the paperclip and paste go to the box you use (the thread's reply box has its own paperclip and takes a paste while the cursor is in it). A file that lives only in iCloud Drive (not yet downloaded) starts downloading when you attach it, so the upload may wait for that. Up to 5 files of at most 50 MB each; the server may set a lower limit and will say so. Files keep uploading if you switch channel; they wait in their own channel's box. If posting fails, your text and the files (still uploaded) come back to that box so you can send again without uploading twice. Replies in a thread carry files the same way (they wait with the reply's draft while the thread is closed, and are lost on sign-out). While the file picker is open, the rest of the window waits like for any other window.

### The message box

The box is a rounded frame: the text on top, a row of icon buttons under it. Left: **Aa** (the formatting bar), and when the bar is on, **Preview** (the eye). Right: an **emoji** button (opens the emoji picker; the choice is put into the box as `:name:`), the **paperclip** and the round **Send** button. Every icon has a tooltip and a screen-reader name. The same box is used in the thread reply panel.

**Message priority** (the circled **!**, channel box only, hidden if your server turned it off): choose **Standard**, **Important** or **Urgent**, and switch on **Request acknowledgement** ("An acknowledgement button will appear with your message") and, for Urgent, **Send persistent notifications** ("Recipients will be notified every N minutes until they acknowledge or reply"). Changes apply at once; click outside the popover or press Esc to close it. A chip above the text shows what the message will carry; its x clears it. The priority shows on the message as an **IMPORTANT** or **URGENT** tag. People who did not write it get an **Acknowledge** button (press again to take it back); everyone sees "N acknowledged", with the names when you hover.

**Burn on read** (the flame, channel box only, hidden unless your server has it on and your licence allows it): press it and the chip **BURN ON READ (10m)** appears (the time is set by your server's administrator); press it again to turn it off. Readers see "Click to reveal"; once they open it the message shows a countdown and a **Burn now** link, and then it is gone for them (removed from the list, Pinned and Saved; a screen reader says "Message burned"). Burn-on-read messages have no reactions, replies, edits or saving, and notifications never show their text. If you open the app again, an already opened one asks you to reveal it again. Your own burn-on-read messages show a **BURN ON READ** tag and stay readable for you, with **READ BY 1 OF 3** (hover for the web client's wording), a countdown (**DELETES UNREAD IN 6D 17H** until everyone opened it, then **DELETES FOR EVERYONE IN 04:32**, both by the server's clock) and a **Delete for everyone** link that removes it for all readers at any time (after a confirmation; it cannot be undone). If the server refuses to send it (for example in a message to yourself), the text and the setting come back. If the server sends it as an ordinary message instead (an older server, or the feature is off for your team), a red banner says so and offers **Delete message**, so you can take it back. Files in a burn-on-read message can only be looked at: there is no Save or Open for them.

**Aa** shows a bar of Markdown buttons: **Bold**, **Italic**, **Strikethrough**, **Heading**, **Link**, **Inline code**, **Code block**, **Quote**, **Bulleted list** and **Numbered list**. This is a Markdown *source* editor with a formatting bar, not a WYSIWYG editor: the buttons insert or remove the Markdown characters around your selection, and pressing a button again undoes it. A button is drawn pressed when the cursor is inside text it formats. List, quote and heading buttons work on every selected line; **Link** makes `[your words](url)` with `url` selected for you to type over (with nothing selected it inserts `[text](url)` with `text` selected; if the selection is a web address it becomes the target and the cursor waits between the brackets); **Code block** puts the fences on their own lines. **Preview** shows the message as it will look (read only, at least as tall as the box was) in place of the text; links in it are checked like links in posted messages. The bar on or off is remembered. Spaces at the ends of a selection stay outside the markers, and an italic next to a letter uses `*` (an underscore inside a word is no emphasis in Markdown). Shortcuts (only while the cursor is in the box, no window is open, and with exactly these keys): **Cmd+B** bold, **Cmd+I** italic, **Cmd+Shift+X** strikethrough, and on macOS **Cmd+Alt+K** link, **Cmd+Alt+E** inline code, **Cmd+Alt+C** code block; on Windows and Linux **Ctrl+B**, **Ctrl+I**, **Ctrl+Shift+X**, **Ctrl+Shift+K**, **Ctrl+Shift+E**, **Ctrl+Shift+C** (Ctrl+Alt is AltGr on many keyboards). Lists, quote and heading have no shortcut. (**Cmd+K** is still the channel switcher.) The preview and the formatting bar are closed again when you switch channel or close the thread. The text area grows with what you type up to a height, then scrolls.

## Autocomplete: mentions, channels, emoji and commands

In the message box, or the reply box of a thread, type `@` and the start of a name: `@channel`, `@all` and `@here` first (in channels, not in direct messages), then people of this channel, then people you have seen in this session, then other people on the server (the server is asked about 150 ms after you stop typing, so the last rows can appear a moment later). Type `:` and at least two letters for an emoji name. A list of up to 8 suggestions appears above the box: **Up/Down** to move, **Tab** or **Enter** to insert, **Esc** to close (or click one). Mentions are inserted as `@name ` with a trailing space. Type `~` and the start of a channel name to complete channels of this team (yours first, then others the server finds; inserts `~name `). A `/` as the very first character suggests slash commands with their hint and description. `//`, a path such as `/usr/bin` and a `/` later in the message never trigger it. With no list open, Enter sends as always. A screen reader hears how many suggestions there are and the highlighted one.

## Slash commands

A message whose first word is a command the server knows (the list comes from the server when you open a team; the built-in ones such as `/me`, `/shrug`, `/away`, `/dnd`, `/online`, `/offline`, `/join ~channel`, `/leave`, `/msg`, `/header` and `/purpose` work even before it arrives) is run on the server instead of being posted. This works in the channel box and in the thread reply box.

- To post text that starts with a slash, start with `//` (it is posted as typed, both slashes) or with a space. Any first word that looks like a command name is sent to the server, even one it does not list (so a command is never posted by accident); an unknown one (a typo, `/home`) comes back with the server's reason and your text. A path with a second slash (`/usr/bin`) is posted as text.
- What the command answers for you alone (an ephemeral answer, for example "You are now away") shows in a box above the message box until you dismiss it with the cross or change team. Answers that the server posts in the channel appear as normal messages.
- If the server refuses the command, the reason is shown and your text comes back into the box. A command cannot carry attached files.
- A command that points somewhere (for example `/join`) takes you there when it is a page of this server; an `https` address opens in your browser; anything else is not opened.
- Status commands refresh your status dot; join, leave, msg and similar reload the channel list.
- Commands that need a dialog (forms of integrations and apps) are not supported yet: the status line says so.

## Editing and deleting your messages

Hover over one of your own messages, click **More actions** (the three dots) and choose **Edit** or **Delete**. Edit turns the message into a text box: **Enter** saves, **Shift+Enter** adds a line, **Esc** cancels. The new text shows at once. If the server refuses the change, the old text comes back, your text returns to the box (when the message is still on screen) and the reason is shown. You can edit only one message at a time: start another and you are asked to save or cancel the first. Unsaved changes survive switching channels and come back the next time you edit that message. A message you changed is marked "(edited)". Delete asks for confirmation first and cannot be undone. When someone else edits or deletes a message, you see it change or disappear straight away, in the channel and in an open thread (deleting the first message of the open thread closes the panel). Editing other people's messages, even as an administrator, is not supported yet.

## Reactions

Reactions show under a message as small chips (the emoji and how many people used it); a chip with a teal outline includes yours. Click a chip to add or remove your reaction. Hover over a message and click the smiley (**Add a reaction**) in the bar to open the picker: every emoji in scrollable categories (use the icons on top to jump to one), the ones you use most first and your server's custom emoji at the end; typing searches all of them by name and **Enter** picks the first hit (**Esc** closes it). Others' reactions appear live. Hover over a chip to see who reacted (up to 10 names, then "and N more"). Emoji that only your server knows (custom emoji; PNG, JPEG, GIF and WebP; animated ones play, up to 40 frames, in the picker and on reaction chips) show as their picture on the chip and are listed in the **Custom** section at the end of the picker (they load as you scroll to them; typing searches them too); the `:` suggestions offer them as well. A custom emoji whose picture cannot be loaded shows as `:name:` (hover it in the picker to see why); in message text custom emoji are always `:name:`, and the quick bar offers standard emoji only. If a click fails (for example the server refuses), your chip is put back and the reason is shown, and the message is refreshed from the server. After a long disconnect, reactions on messages far above the newest ones are refreshed when you reopen the channel.

## The message bar

Hover over a message and a small bar appears at its right: your **three most used reaction emoji** (one click reacts), the smiley to **add a reaction** (opens the picker), a star to **save** the message (click again to unsave), a reply arrow to **reply** in a thread (in the channel list), and **More actions** (three dots) with Edit and Delete (your own messages), Pin to channel / Unpin, Mark as unread, and Copy text. In a narrow panel the least important buttons drop out first (the emoji, then save, then reply, then add reaction; More actions always stays). Your most used emoji follow you: matterless reads and updates the same "recent emoji" list as the Mattermost web app where the server allows it, and starts with a thumbs up, a grinning face and a check mark.

## Channels

Press **Ctrl+Shift+L** (**Cmd+Shift+L** on a Mac) or click the compass at the top of the sidebar (**Browse channels**). The window has four tabs (the last, **Direct messages...**, opens the Direct Messages window described above).

- **Browse channels**: public channels of this team that you have not joined, with their purpose. Type to filter (the server searches after a short pause); click **Join** to join and open the channel. Only the first 1000 channels are listed without a filter. Private channels you are not in are not shown.
- **Archived channels**: archived channels the server shows you, with **Restore...** (asks first; needs permission, otherwise the server's reason is shown). A restored channel is back in your sidebar if you are a member of it.
- **Create** (also **Create new channel** in the sidebar **+** menu and the **Add Channels** row): **Channel name** (up to 64), the address it will have (`server/team/channels/<web name>`) with an **Edit** link, **Public** (anyone can join) or **Private** (only invited members), an optional **Purpose** (up to 250) and, while sidebar categories are on, **Add to category** (Channels unless you pick another). The web name follows the name (lowercase letters, digits, `-` and `_`; accents are dropped, so *Café* is `cafe`; other scripts are dropped and then you type the web name) until you edit it; it must be 2 to 64 characters, start and end with a letter or digit, and not be `town-square`, `off-topic` or a channel you already see. **Create channel** stays off until the form is valid; a name the server refuses (taken) is shown under the web name, any other reason under the name, and your form stays. **Enter** in the name box creates. If your roles do not allow public (or private) channels that choice is not offered; if they cannot be read, both are shown and the server decides. On success the new channel opens (and is put in the category you chose). Closing with text typed asks "Discard changes?".
- **Direct messages...**: opens the Direct Messages window (below), which replaces the old "New group message" tab.

**Leave** and **Archive** are in the channel's top bar (public and private channels only, not direct or group messages). Leaving asks first and then opens town square (or another channel); a public channel can be joined again from **Browse channels**, a private one only if someone adds you. The server refuses to let you leave the team's default channels (such as town square): its reason is shown. **Archive** closes the channel for everyone and needs the channel's name typed to confirm; you may not have permission, and then the server says so. To bring an archived channel back, use the **Archived channels** tab of the browser. If a request fails, the reason is shown in the window and nothing changes. Other people's joins, leaves and archives show up in your sidebar the next time the list is refreshed (after a reconnect, a switch of team, or your own action).

## Channel details and members

Click **Details** in the channel's top bar. The window shows the channel's name, its type (public, private, direct or group message), the member count and the members, sorted by name, with a dot for presence when it is known (up to 200 are listed; beyond that it says "Showing 200 of N"). The top bar itself shows the channel's header after its name (one line, cut to the room there is), or the purpose if there is no header.

In public and private channels the Details window also has **Name and type**: edit the display name (2 to 64 characters) and the web name (2 to 64 of lowercase letters, digits, `-` and `_`, starting and ending with a letter or digit), then **Rename...**; a confirmation says what changes (changing the web name breaks old links). **Make private...** / **Make public...** also asks first. Not offered for town square. If you lack permission the server says so in the window and nothing changes.

In a public or private channel you can change the **Header** and **Purpose** and click **Save** (only what you changed is sent). To add someone, type at least two letters of their name under **Add people** and click **Add** next to the person; people who are already members are not offered. **Remove** next to a member asks for confirmation first (you cannot remove yourself here: use **Leave**). Editing, adding and removing need permission in that channel; if the server refuses, its reason is shown in the window and nothing changes. After an add or remove the list is read from the server again. Direct and group messages show the participants and the header read-only. Roles (admin, guest) are not shown yet, and changes other people make while the window is open show up only when you open it again. **Esc** closes the window.

## Favorites and muting

Right-click a channel or direct message in the sidebar, or use the star (**Favorite**) and crossed bell (**Mute**) icons in the channel's top bar. Favorites are listed in **Favorites** at the top of the sidebar and stay there even when they have unread messages (their badge shows in place; other unread channels still go to **Unreads**). **Mute** dims the channel, raises its unread mark only for mentions (`@yourname`; a muted direct message shows no mark) and sends no desktop notifications for it, even for mentions. Both settings are shared with the web app and your other devices; they are read when you sign in, and mute state again at every channel refresh. If the server refuses a change the reason is shown and the change is undone. While the server's sidebar categories are in use (see below) Favorite moves the channel into the **Favorites** category and Unfavorite moves it back to **Channels** or **Direct messages**. Alt+Up/Down steps through channels and direct messages by name, ignoring sections, as before.

## Sidebar categories

**Experimental, off by default.** Turn on **Settings > Display > Use my server's sidebar categories (experimental)**. It has not been tested against every server. When on, the app reads your categories and **writes your changes back to your account on the server**: `PUT .../channels/categories` (collapse, sort, move, rename, the channel lists) and `PUT .../categories/order`, plus `POST` (new) and `DELETE` (delete). When off, the app uses its own grouping and reads and writes no categories at all.

The sidebar shows your Mattermost categories (Favorites, Channels, Direct messages and any you made), in the order and with the folding and sorting you set on the server, so the web app and your other devices show the same. Changes made elsewhere appear within a moment. If the server does not offer categories (an old one) or the request fails, the sidebar keeps its own Favorites / Unreads / Channels / Direct messages grouping (there is no separate Unreads section while categories are in use: unread channels are bold with a badge, in place).

- **Fold / unfold**: click the category title. A folded category still lists its unread channels and the channel you have open. Saved on the server.
- **Sort**: right-click the title: alphabetically, by recent activity, or manually.
- **New category**: right-click any title, **New category…**. **Rename…** and **Delete…** are for your own categories; deleting one moves its channels back to Channels or Direct messages and deletes nothing else.
- **Move a channel**: right-click it, **Move to…** and pick a category. **Move up** / **Move down** reorder it inside its category (this puts the category in manual order). **Move category up / down** on a title reorders the categories.
- Category names are at most 22 characters and must differ from the other names; the dialog shows a counter.
- **Move to…** offers Favorites, your own categories and the channel's own home (Channels for channels, Direct messages for direct and group messages), because the server accepts nothing else.
- A category you muted on the server shows "(muted)" on its title; this app does not mute its channels for that (mute channels one by one).
- If a change is refused, the changes queued after it are dropped and the list is read again from the server (which shows what really happened). If you turn the option off while changes are still waiting, they are dropped (a note is shown).
- Changes are sent one at a time, in order. If an event from the server says the list is out of date, an edit is refused with a note until it is refreshed; try again in a moment. Joining, leaving or archiving a channel refreshes the categories.
- Drag and drop is not available; use the menu items above.
- A change is shown at once and undone with the reason if the server refuses it.

## Teams

**Team menu**: click the team name at the top of the sidebar. **Team settings** and **Manage members** need you to be a team admin or system admin (the entries are hidden otherwise, and the server may still refuse); **Invite people** is always shown and the server decides whether you may invite; **Create a team**, **Join another team** and **Leave team** are always there. Whether you manage the team is read when you open the menu.

**Create a team**: a team name (up to 64 characters) and a URL name (made from the name, you may change it: 2 to 64 lowercase letters, digits or hyphens; names the server keeps for itself are refused). **Public team** lets anyone on the server join. Your server may refuse (not everyone may create teams); its reason is shown. The new team opens at once.

**Invite people**: type or paste email addresses separated by commas, spaces or new lines (up to 20; wrong ones are named and nothing is sent; more than 5 asks you to confirm first) and **Send invitations**. **Copy invite link** puts the team's link on the clipboard (members who may not invite get no link from the server, so the button stays off); anyone with it can join, so share it only with people you want in. If the server has no email set up the window says so. Inviting existing users by name is not available.

**Team settings**: *Info* has the team name (up to 64) and description (up to 50); the icon is the team's picture if it has one (read from the server; no upload here yet), else its initials. *Access* has **Public team** (making a public team private makes the server regenerate its invite link), **Allowed email domains** (comma separated; only those addresses can join) and **Regenerate invite link**, which asks first because the old link stops working. **Save** sends only what you changed. Closing with edits asks "Discard changes?".

**Manage members**: the team's members, 50 at a time (**Load more**, at most 1000 listed), or type a name and press Enter to search (a search typed while another one runs is sent after it). **Make admin** / **Remove admin** and **Remove** each ask first and name the person and the team; you cannot remove yourself here (use **Leave team**), and the team's only admin cannot be demoted or removed. A refusal from the server is shown in the window.

**Join a team**: click **+** under the teams. The window lists the open teams you are not in (up to 200) with their description; **Join** adds you and opens the team. A team that needs an invitation is not listed: paste its **invite link** (`your-server/signup_user_complete/?id=…`, or the link from an invitation email) or just the code into **Invite link or code** and click **Join with invite** (or press Enter). Only links for the server you are signed in to are accepted (anything else is refused and never opened). A code the server calls invalid or expired, or any other refusal (the server's own reason, for example an email domain that is not allowed), is explained in the window; links may be up to 1000 characters; if you are already a member the team simply opens. If the server refuses a plain join, the window says an invitation is needed. **Leave a team**: right-click it on the rail, **Leave team…**; you confirm first. You lose access to all of its channels (your messages stay); you can only come back if the team is open or someone invites you, and the server may refuse (for example a team managed by a group). If you leave the open team, matterless opens another one and says so. Live changes show without a restart: you are added to a team, a team is renamed, deleted or restored, or you are removed from it (if the open team goes away another opens and the status line says so). Changing the order of teams is not possible here (the web app does that).

## Direct and group messages

Open the **Direct Messages** window with the **+** that appears at the right of the *Direct messages* title in the sidebar (hover the title), **Cmd+Shift+K** (**Ctrl+Shift+K**), the **Direct messages...** tab of Browse channels, or the **Create a direct message...** row of the quick switcher (Cmd+K), which shows when what you typed matches no one (your text is carried over).

- Type at least two letters: people of this team (active accounts only, at most 50, the server searches after a short pause) appear with their picture, name, `@username` and presence dot; **Conversation open** marks people you already have a direct message with. With an empty box your 10 most recent direct and group messages are listed.
- **Click** or **Enter** adds a person as a chip (click the chip to remove it). **Up/Down** move, **Esc** closes, **Tab** reaches the **Go** button. With the box empty and people picked, **Enter** presses **Go**.
- One person: **Go** opens (or creates) the direct message. Two to seven: it opens (or creates) the group message; the same group again finds the existing conversation. An eighth person is refused with a message. If the server refuses (for example the person cannot be found), the reason is shown in the window and nothing changes. A group cannot gain or lose members later.
- A recent group message opens when clicked.

From a **profile card** the **Message** button does the same for one person (also for people you have no conversation with yet). The card opens from an @mention, a message author, and now from a name in the channel **Details** member list. Not done yet: the card's local time, last-seen line and Add to channel button.

## Profiles

Click a person's picture or name in a message (also in the thread panel) to open their profile card: picture, name, `@username`, nickname, position, email and presence. The server decides what you may see: a field it does not send (often the email) is simply not shown. **Message** opens the direct message, **Mention** puts `@username ` at the end of the message box in the open channel, **Copy @username** copies it. Esc closes the card. Mention always goes to the message box of the open channel, also when the card was opened from the thread panel.

To edit your own profile, click your picture or name at the bottom of the sidebar, then **Your profile...** and change first name, last name, nickname or position, then **Save**. If the server refuses (some fields are locked when accounts come from LDAP or SSO) its reason is shown. Your picture is changed in the server's website; local time is not shown yet. Profile text from the server is shown as plain text, cleaned and cut to a sensible length.

## Presence dots

Each direct message in the sidebar has a dot in front of the person (on the corner of their picture, or alone in the plain sidebar): green filled is online, amber is away, red is do not disturb, a grey ring is offline (or unknown). They are fetched at sign-in and after a reconnect, refreshed every minute, and change sooner when your server pushes the change. Hover a dot for its meaning. Only your first 499 direct-message partners are tracked. To set your own status, click your picture or name at the bottom of the sidebar (it highlights when you hover it, and Tab and Enter work too) and choose Online, Away or Offline, or **Do not disturb** and for how long (Don't clear, 30 minutes, 1 hour, 2 hours, or Tomorrow, which is 9:00 the next morning in your time zone). While Do not disturb is on, no desktop notification appears; unread marks and the badge still count. The menu says "until 14:30" when the end is known (the server's end time is read every minute, so one set elsewhere or with `/dnd` shows too; with no known end it stays on until the server turns it off). The same menu has **Set a custom status...**: pick an emoji (the same picker as reactions), type up to 100 characters and choose **Clear after** (Don't clear, 30 minutes, 1 hour, 4 hours, Today, This week, which means until the end of Sunday). Your status shows after your name at the bottom of the sidebar (hover it for the text) and on your profile card for others; it disappears when it expires, and **Clear custom status** removes it. Recent statuses of this session are offered for one click. Custom emoji cannot be shown in a status (the text is shown without it), and a status of another person appears on their profile card once you have opened it or the server pushed an update.

## Typing indicators

Above the message box you see who is typing in the open channel ("alice is typing…"); it fades after a few seconds or when their message arrives. While you type, others see the same about you (the app tells the server at most every 4 seconds, and never for an empty box). Typing in a thread's reply box is not shown or sent yet.

## Pinned and saved messages

Hover a message and use **More actions** (the three dots) → **Pin to channel** (or **Unpin from channel**), or click the star to save it for yourself (or unsave it). Pinned messages show "Pinned", saved ones show "Saved" (only you see that). If the server refuses a pin, for example because you may not pin here, the reason is shown and the change is undone. In a narrow thread panel there may be no room for these buttons; use the channel view.

Click **Pinned** in the channel's top bar (up to 100, newest first), or **Saved messages** in the sidebar (or **Ctrl+Shift+S**, **Cmd+Shift+S** on a Mac), to open a large window with the full messages: formatted text, pictures, video posters, files and link previews, as in the channel. Saves made on another device show up after you sign in again.

- **Search** (Cmd+F or Ctrl+F focuses it): every word must appear in the text, the author, the channel name or a file name; capitals and accents do not matter ("cafe" finds "Café"). Only the messages loaded so far are searched.
- **Filters**: channel (Saved only), who wrote it, Files, Pictures, Videos, Links (all chosen must apply), date (last 24 hours, 7 or 30 days) and the order (newest or oldest first; the server keeps no time for when you saved a message, so the order is by when it was written). The title area shows "12 of 47"; a "+" means more can be loaded. **Clear filters** resets them.
- **Load more** fetches the next 50 saved messages, up to the newest 500.
- Each message has **Jump to message** (shows it in its channel and closes the window), **Open thread**, **Copy link** and, in Saved, **Unsave** (an **Undo** appears at the bottom). The star on a message also saves or unsaves it.
- Keyboard (only while this window is the front one): **Up/Down** choose a message, **Enter** jumps to it, **Delete** unsaves the chosen message in Saved (only after you chose or clicked a message, never while the search box has the focus), **Cmd+F** focuses the search, **Esc** closes. The message buttons here are Save, Reply (opens the thread), Copy text and Copy link; reactions, editing, pinning and deleting are not offered, jump to the message for those.
- Edits and deletions that arrive live update the window. A message unpinned elsewhere leaves the Pinned window.

## Searching messages

Press **Ctrl+Shift+F** (**Cmd+Shift+F** on a Mac), type what you are looking for and press **Enter**. Results (50 at a time, newest first) show the channel, who wrote it, when, and the start of the message with your search words highlighted. Click one to jump to the message (see "Links to messages"). **Load more** fetches the next 50 (up to 200 in all). The server understands: `"exact phrase"`, `-word` (leave out), `word*` (starts with), `#hashtag`, `from:name`, `in:channel-name`, `on:2026-12-19`, `before:2026-12-19` and `after:2026-12-19`; a line under the box lists them, and a date that is not `YYYY-MM-DD` is flagged before you search. After `from:` (and a letter or more) or `in:` the window suggests people and channels you are in: click one, or press **Tab** for the first. `in:` takes the channel's short name (the part in its address), so a display name with spaces will not match. By default only channels you are a member of in the current team are searched; tick **Include other teams and archived channels** to search all your teams and archived channels (needs a recent server; an older one shows its refusal; results from other teams are listed but cannot be jumped to). With an empty box the last 10 searches show as chips: click one to run it again, **Clear** forgets them. They are kept in the config file in plain text (the search text only, never results), at most 256 characters each. They belong to the server and user that made them: signing out, or signing in as someone else, clears them. **Esc** or a click outside the window closes it. Press Enter again to repeat a search, for example after an error.

## Notifications

You get a desktop notification when someone sends you a direct or group message or mentions you (`@yourname`, as a whole word), unless you are already looking at that channel with the window in front. The notification shows the sender and the first part of the message, so anyone who can see your screen or lock screen can read it; use the **Desktop alerts** bell (bottom right of the sidebar, a bell when on and a crossed bell when off; hover it for an explanation) to switch them off. It is a master switch for this computer, saved between launches; which messages notify you is chosen in Settings > Notifications and per channel, and Do Not Disturb silences them too. Unread badges and counts are not affected. If the system refuses a notification, a hint appears under the buttons. This is best-effort: on macOS the app cannot always tell that notifications are blocked, so no hint does not prove they arrive. The bottom of the sidebar always stays in place: your picture and name, one button that opens the account menu: status, custom status, your profile, and the Admin console if you may use it, and under it three small icon buttons: Desktop alerts, **Settings** (gear) and **Sign out** (arrow). At most one notification per channel appears every three seconds. The window title shows `(N) matterless` while N mentions are waiting. On a Mac the Dock icon shows the same number (`99+` above 99), or a dot when only unread messages (no mentions) wait. **Clicking a notification** opens its channel (if it is in the current team) and brings the window forward; this works on macOS only, and only while fewer than 8 notifications are un-dismissed (a notification still waiting after about 5 minutes stops counting, but may no longer react to a click). Notifications and counts keep updating while the window is minimised or hidden.

What counts as a mention follows your Mattermost settings (read when you sign in, or when you save your profile; changes made elsewhere need a new sign-in): `@yourname`, your first name if that option is on, your own keywords (comma list, whole words, case does not matter, at most 50, no spaces), `@channel` / `@all` / `@here` if that option is on, and replies in threads as your "Reply notifications" setting says (threads you started or took part in, as far as they are loaded). Your global desktop level (all messages, mentions, nothing) applies unless the channel has its own.

**Notification preferences** per channel: right-click a channel in the sidebar, or use the **Notifications** bell in the channel's top bar. Choose the desktop level (Default / All new messages / Mentions only / Nothing), whether the channel is marked unread for all messages or only mentions, and whether to ignore `@channel`, `@here` and `@all`. The dialog shows "Loading…" while the settings of a channel it does not know yet are fetched; it closes with **Cancel**, the **x** in its corner or Esc (a click outside does nothing, so edits are not lost) and is a modal like the others. **Save** sends only the settings you changed to the server, so the web app and your other devices see them; if the server refuses, the reason is shown and the change is undone. **Mute** is the same setting as "Only mentions" for unread marks, and a muted channel sends no desktop notifications unless you chose a level other than Default for it. Not supported: mobile push settings, "only when away" and the `@here` online-only rule (`@here` counts like `@channel`), live updates of these settings from other devices (they are re-read at each channel refresh; your global settings only at sign-in) (a channel of another team is fetched when you open its dialog). On macOS, notifications from the development build (`cargo run`) are attributed to Finder, because the app has no bundle identity yet; a packaged app will carry its own name and icon. If notifications are blocked or unavailable, nothing appears and the app is otherwise unaffected. On Linux, message text is shown as plain text, never as links or formatting.

**Settings** (the Settings button at the bottom of the sidebar, or Cmd+, on a Mac / Ctrl+, elsewhere) is one window that always keeps the same size (smaller only on a small screen), with the sections in a menu on the left and the page, which scrolls, on the right: *Display*, *Sidebar*, *Notifications*, *Advanced*, *Security* and *Keyboard shortcuts*. Settings marked **(account)** are Mattermost preferences kept on your server, so they follow you to your other devices: they are read when you sign in, and saved when you change them; if the server refuses, the reason is shown and the setting goes back. They are: clock (a 12 or 24-hour choice is saved; "Follow system" is only kept here), message display (standard or compact), website link previews, pictures that messages link to, grouping unread channels in the sidebar, and sending with Enter or Ctrl+Enter (Cmd+Enter on a Mac; or Enter except inside a code block). *Notifications* has the app's own choices ("As my account is set", "All messages" or "Nothing", and a sound) and, under **My account**, your Mattermost notification settings: desktop level, first-name and @channel mentions, extra mention words, reply notifications, and (kept for your phone and email, not used by this app) mobile push and email. Some Mattermost settings do not exist in this app (teammate name display, time zone, collapsed reply threads, channel display, language, join and leave messages, draft sync, start at login, tray icon, spell check, hardware acceleration): they are listed greyed out with the reason. The **number of direct and group messages shown** in the sidebar does exist (Sidebar settings; 10, 15, 20 or 40, default 20, kept on your server as `limit_visible_dms_gms`). Password changes and multi-factor authentication are done in the web app. Up and Down move between the sections of the menu. The window keeps its size when you change Text size. Changes apply and save at once.

**Row menus:** hover a channel, direct or group message row and a **...** appears at its right end (the unread badge slides left to make room); click it, or right-click the row, or focus the row (Tab) and press Shift+F10 or the Menu key. The menu has: **Mark as read** or **Mark as unread** (for a channel other than the open one the newest message is looked up first), **Favorite** / **Unfavorite**, **Mute** / **Unmute**, **Notification preferences...**, **Move to...** (only with the server's sidebar categories on: your categories and **New category...**), **Copy link** (channels and direct messages; needs the server address and team name), **Add members...** (channels: opens the channel's Details), and at the bottom **Leave channel...** (asks first; not offered for town square, which the server refuses) or, for direct and group messages, **Close conversation** (red, no question, like the web app). Closing hides the conversation from the sidebar by setting your account's `direct_channel_show` / `group_channel_show` preference to false, so your other devices hide it too; opening it again (quick switcher, Direct Messages window) shows it, and so does a new message in it (the preference is set back once, as the web app does), so it does not vanish again after you read it. It works in the server's sidebar categories too, and closing or opening on another device shows here at once. If the server refuses, the row comes back and the reason is shown. Favorite and mute show at once and are undone if the server refuses.

**Section menus:** hover the *Favorites*, *Channels* or *Direct messages* title (or right-click it) for a **...** next to the title: **Mark category as read** (every unread channel in it; the marks are sent a few at a time, at most 200 per click (the status line says "Marked 1 channel as read" or "Marked N channels as read", or "Marked 200 of 300 channels as read; run it again for the rest"), and above 20 channels you are asked first), **Sort alphabetically** / **Sort by recent activity** for Channels and Direct messages (kept in the settings file for this computer), and for Direct messages **Show...** 10, 15, 20 or 40 conversations (also in the categories' Direct messages; your account's `limit_visible_dms_gms` setting, which follows changes made on other devices: the most recently active ones, plus any that are unread or open; default 20 as in the web app; a custom category's direct messages are never limited). With the server's sidebar categories on, the category menu also has **Mute category** (the category's `muted` flag; the title says "(muted)") next to the sorting, moving and renaming entries it already had.

**Folding the sidebar:** Favorites, Channels and Direct messages each have a header with an arrow (click it, or Tab to it and press Enter or Space). A folded section hides its channels except the unread ones and the one you have open, and shows the number of mentions on its header. Unreads has no arrow, because everything in it is unread. Which sections are folded is remembered in the settings file. (With your server's sidebar categories on, those categories fold the same way, as before.)

## Accessibility

- **Screen readers**: buttons, sidebar rows (with unread, muted and presence), avatars, message actions and list rows have names. A new message in the open channel is read out, and so is "Connection lost". This relies on the operating system's accessibility support (VoiceOver on a Mac) and has not been tried with every reader.
- **Contrast**: both themes meet WCAG AA (4.5:1) for text, checked by a test.
- **Keyboard only**: every window closes with Esc; see the shortcuts above. Settings has a **Keyboard shortcuts** tab.
- **Text size** (Settings, Display): Small, Default, Large or Extra large; the whole window scales.
- **Play animations** (Settings, Display): turn off to show animated emoji and GIFs as a still first frame.
- **Reduce motion** (Settings, Display): turn on to make screens, dialogs and lists change instantly instead of fading in. Off by default. Nothing is redrawn while the app is idle either way.

## Admin console

If your account on the server has any System Console permission (a system administrator, or a manager or read-only admin role), the menu you get by clicking your name at the bottom of the sidebar has **Admin console…**, but only after you turn on **Show the admin console preview (pages are not built yet)** in Settings (Advanced; off by default, because the pages are placeholders). Nobody else sees it. To decide this the app reads your roles from the server when you sign in; it makes no other admin request for people without access.

The window keeps one size. The menu on the left lists the categories; click a category's arrow and name to fold it, and Up and Down move between entries. Only the pages your permissions allow are listed, and a page you may read but not change says "Read-only". The server makes the final decision either way.

Today the pages are placeholders that say what is planned (users, teams, channels, statistics, settings and more); the console cannot change anything yet. Pages that only exist in Mattermost Enterprise are not listed.

## The channel's top bar and the sidebar's bottom

The channel's top bar has icon buttons, left to right: Notifications (bell with a dot), Mute (crossed bell, tinted while muted), Favorite (star, filled and tinted while it is a favorite), Pinned messages (pin), Files, Details (i) and a **...** menu with Leave channel and Archive channel. Hover an icon for its name. When the window or the thread panel leaves too little room, the icons furthest left move into the **...** menu (with their names) so that the channel name is never covered; the purpose is cut with an ellipsis and shows in full when you hover it. Code blocks in messages have a small copy icon at the top right (a 28 pt button; it shows a tick after copying, which stays until the pointer leaves it). Dialogs (Settings, Admin console, Saved, Pinned, Files, the switcher and the others) all dim the window behind them the same way.

## About, the logo and the licence

The window and the login screen show the matterless logo. Click **About** at the top of the sidebar (or **About matterless** on the login screen) to see the version, the licence (GNU GPL version 3 or later, no warranty), that matterless is unofficial and not made by Mattermost, the notices for the parts it uses, the address of the source code, and the **Check for updates** button and the time of the last check (see [Updates](#updates)). **Third-party licences** opens the licence text of every library and bundled font (scroll; very long lines are cut, the file `THIRD-PARTY-NOTICES.md` has them whole); **Back** or **Esc** returns to the About window, and **Esc** again (or the **x**) closes it.

## Updates

About an update check once a day (and when you press **Check for updates** in About), matterless asks `github.com` for the small file `latest.json` of the newest release and its signature. The file is only believed if the signature matches the key built into matterless; otherwise nothing happens. The request carries no cookies, no sign-in, and nothing about your server or account (only the version in the User-Agent, and your IP address as for any web page). It does not need you to be signed in, and it installs nothing.

When a newer version exists, a quiet bar appears at the top of the window: **matterless X.Y.Z is available**, **What's new** (opens the release page in your browser; hover for the first lines of the notes), **Download** (opens the installer file for your system in your browser: you install it yourself for now; installing from inside the app comes later), **Later** (hides the bar until the next launch) and **Skip this version** (never mention that version again; a newer one still shows, and pressing **Check for updates** in About shows a skipped version again). A failed automatic check says nothing and tries again in an hour; a failed check from About says why in one line. About also shows when the last check ran.

Settings > Advanced > **Check for updates** switches the daily check off (it is on by default). A build that does not have an update key set (every build until the maintainer adds one) never checks, and About says so.

## Not supported yet

A native save-as dialog for received files (they go to Downloads), fetching a picture from a link in message text yourself (only the previews the server made for such links show, see Link previews), skin-tone emoji, custom emoji inside message text, a notification for messages that arrived while you were offline (they do raise the unread badge), working live updates behind a web proxy (normal requests honour it, the live connection does not yet), a taskbar badge on Windows and Linux, clicking a notification to open the channel on Windows and Linux, a tray icon or start at login, a time-zone setting, a custom status in lists and message headers, a date-and-time "clear after", multiple servers, channel roles, converting group messages to channels, and video on systems other than macOS. The plan is tracked in beads (`bd list`).

## Troubleshooting

| You see | Try |
|---|---|
| A red line after login with an error ID | The message comes from the server. `mfa…` means a wrong or expired MFA code; `invalid_credentials` means a wrong password or username (try your email). |
| Unsent text disappeared after Sign out | Sign out deletes saved drafts; a session ended by the server, switching channels, closing a thread and quitting keep them. |
| Amber banner at the top | The live connection failed several times; the app keeps retrying. See "The connection banner". |
| No messages appear live | The app checks the live connection every 30 seconds and reconnects after about 90 seconds of silence (for example after your laptop sleeps). Once the new connection is working it refreshes the channel list, unread counts and the open channel. |
| "The server ended your session" | Your session was revoked or expired while the app was open. Log in again. |
| "use https://" | The app refuses to send your password over plain http. Use the `https://` address. |
| macOS asks for the keychain password and it is rejected | The keychain's password has drifted from your Mac password. Two ways around it, both for development: `MATTERLESS_NO_KEYCHAIN=1 cargo run` makes the app never touch the keychain ("Stay signed in" becomes unavailable and you log in each time); `MATTERLESS_TOKEN_FILE=1 cargo run` keeps the sign-in in a private file instead (see "Development mode: keep the sign-in in a file" above). To remove an old saved sign-in from the keychain, run `security delete-generic-password -s matterless -a <your server address>` in Terminal (leave out `-a ...` to remove whichever matterless item is found first). Signing out or logging in while the keychain is off cannot touch an old keychain item, so the settings are changed to "do not stay signed in" instead, to make sure a later normal launch cannot resume that old sign-in; tick the box again after logging in normally. A normal sign-out also removes a sign-in left in the session file. |
| Asked about the keychain on every launch | Choose **Always Allow**. A rebuilt development version may ask again. |
