# matterless help

## Signing in

1. Enter your server address, for example `chat.example.com`. If you leave out `https://`, it is added. Only secure (`https://`) addresses are accepted; plain `http://` works only for `localhost`. The address cannot contain a login, a `?query` or a `#fragment`.
2. Enter your username or email and your password.
3. If your account uses multi-factor authentication, enter the current 6-digit code. Codes expire in about 30 seconds, so type it last.
4. Click **Log in**, or press Enter.

Accounts that only sign in through single sign-on (Google, GitLab, SAML) cannot use a password here yet. Servers that use a private or company certificate authority are not supported yet either.

### Staying signed in

**Stay signed in on this computer** is on by default. It saves your server and username, plus a session token in your system keychain. Next time you open matterless it signs you in without asking.

- Your password and MFA code are never saved.
- Untick the box before logging in to be asked every time.
- Logging in to a different server removes the saved sign-in for the previous one.
- If the keychain or the settings file cannot be written, the app tells you in a red line instead of failing silently.
- If your session has expired, you will see "Your session expired. Please log in again." with your server and username filled in.
- **Sign out** (bottom of the sidebar) removes the saved token and asks the server to end the session. If you are offline at that moment the server session stays valid until it expires on its own.

On a Mac, the first time you may be asked whether matterless can use the keychain. Choose **Always Allow**.

## Finding your way around

- **Team rail** (far left): one square per team. Click one to switch.
- **Sidebar**: *Unreads* (when there are any), *Channels* and *Direct messages*. A ring next to a name means a private channel.
- **Message pane**: the open channel's messages, oldest at the top. Messages from the same person within five minutes are grouped.

System notices (people joining or leaving, renames, header changes) are hidden.

## Unread messages

Channels and direct messages with new messages move into **Unreads** and appear brighter. A teal number means you were mentioned, or it is a direct message. The count comes from the server when the app loads. For messages that arrive while it is open, the app counts a whole-word `@yourname` (not `@channel`, `@here` or keywords) and any direct message. Opening a channel marks it read, on the server as well.

## Quick switcher

Press **Cmd+K** (Ctrl+K on Windows and Linux), or click **Jump to…**.

- Type part of a name to filter channels and direct messages.
- Type two or more letters to also search for people you have not messaged yet; choosing one opens a direct message.
- **Up/Down** moves, **Enter** opens, **Esc** closes.

## Sending messages

Type in the box at the bottom and press **Enter** (or click **Send**). Press **Shift+Enter** for a new line. Unsent text is kept separately for each channel, so switching channels does not lose or move it. If a message cannot be sent, your text is put back in the channel it was written in and the reason is shown in red.

## Notifications

You get a desktop notification when someone sends you a direct or group message or mentions you (`@yourname`, as a whole word), unless you are already looking at that channel with the window in front. The notification shows the sender and the first part of the message, so anyone who can see your screen or lock screen can read it; use **Alerts on/off** (bottom of the sidebar, saved between launches) to switch them off. At most one notification per channel appears every three seconds. The window title shows `(N) matterless` while N mentions are waiting.

Not mirrored from the server: `@channel`/`@here`, custom keywords, per-channel mute. On macOS, notifications from the development build (`cargo run`) are attributed to Finder, because the app has no bundle identity yet; a packaged app will carry its own name and icon. If notifications are blocked or unavailable, nothing appears and the app is otherwise unaffected. On Linux, message text is shown as plain text, never as links or formatting.

## Earlier messages

A channel opens with its newest 60 messages. If there may be more, **Load earlier messages** appears above the oldest one; each click adds the 60 before it. The new messages appear above; scroll up to read them. The button disappears when there is nothing earlier. (Right at the start of a long history, one click may find nothing.) Once you have loaded earlier messages, they stay in the list while the channel is open.

## Threads

A message with replies shows **N replies** under it. Click that, or hover over any message and click **Reply**, to open the thread in a panel on the right. The panel shows the original message and every reply, with a reply box at the bottom (Enter sends, Shift+Enter is a new line). New replies appear live. Close it with the **x**, or by switching channel; an unsent reply is kept for next time you open that thread. If the thread cannot be loaded, the panel says so, and it refreshes after a reconnect.

Replies are shown in their thread, not in the channel, so the channel stays readable. If a reply belongs to a thread that started above the messages the app has loaded, it still appears in the channel, marked **Reply in a thread**, so you don't miss it.

## The connection banner

If the live connection drops (your laptop slept, Wi-Fi changed, the server restarted), an amber banner appears at the top: "Live updates paused. Reconnecting…". It goes away on its own when the connection is back, and the open channel and unread counts refresh. While it shows, new messages from others will not appear, and a message you send may fail if you are offline; if it does, your text is put back in the box.

## Not supported yet

Formatting (bold, links, code), emoji, files and images, a dock/taskbar badge, clicking a notification to open the channel, presence, multiple servers and a light theme. The plan is tracked in beads (`bd list`).

## Troubleshooting

| You see | Try |
|---|---|
| A red line after login with an error ID | The message comes from the server. `mfa…` means a wrong or expired MFA code; `invalid_credentials` means a wrong password or username (try your email). |
| Amber banner at the top | Live updates are paused while the app reconnects. See "The connection banner". |
| No messages appear live | The app checks the live connection every 30 seconds and reconnects after about 90 seconds of silence (for example after your laptop sleeps). Once the new connection is working it refreshes the channel list, unread counts and the open channel. |
| "The server ended your session" | Your session was revoked or expired while the app was open. Log in again. |
| "use https://" | The app refuses to send your password over plain http. Use the `https://` address. |
| Asked about the keychain on every launch | Choose **Always Allow**. A rebuilt development version may ask again. |
