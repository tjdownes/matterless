# Accessibility checklist for a person (about ten minutes)

The tests check that names, roles, focus and contrast are there (`src/a11y.rs`). They cannot hear. This list is for what only a person can judge, with VoiceOver on a Mac (bead `mtl-0w0`). NVDA and Orca users can follow the same steps.

**Start.** `cargo run --features demo` with `MATTERLESS_DEMO=1` opens the app with made-up data and no server; for live messages use a test account. Turn VoiceOver on with Cmd+F5. VO means Ctrl+Option. Put the mouse away. Write down what you hear when it is wrong, missing, said twice or too long.

1. **Sign-in form** (sign out first): Tab through it. Each box says its name; the password is not read out.
2. **Sidebar:** Tab to a channel. It says kind, name, unread or mentions, muted. Shift+F10 opens the row's menu and VoiceOver reads the first entry. Esc closes it and you are back on the row.
3. **Messages:** go to the list with VO+arrows. A message says who and what, once. Tab goes to its links and buttons. Go up past the top of the view: it scrolls and keeps reading.
4. **A new message** in the open channel (from another account): it is read once, after what VoiceOver is saying, not over it. One in another channel is not read.
5. **Write:** type in the message box, make a mistake, use the emoji picker (type a name, Enter). The box says what you type. A suggestion list for `@` says the chosen name as you press Down.
6. **A window:** Cmd+, for Settings. Its title is said once, then the first control. Change a switch and a choice: the new state is said. Esc: you are back in the message box and VoiceOver says so.
7. **A question:** right-click menu (Shift+F10) > Leave channel. The title is said although nothing has the focus. Tab finds Cancel; Esc closes.
8. **Burn on read** (a sealed message): VoiceOver says only that it is one. Reveal it: the text is read. After "Burn now" VO+arrows no longer finds the text.
9. **Admin console** (if you are an admin): move in the Users table with the arrow keys. Each row says enough to know who it is. A repeated button, such as Revoke, says whose it is.
10. **Loss of connection:** turn Wi-Fi off. "Connection lost" is said once; when it is back, nothing repeats every few seconds.

**Without VoiceOver:** do steps 2, 3 and 6 with the keyboard alone, once in a dark and once in a light theme and once with Extra large text. You can always see where the focus is.

Put the findings in bead `mtl-0w0`, and then change "What has been tested" in [help.md](help.md#accessibility).
