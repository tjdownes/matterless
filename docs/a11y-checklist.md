# Accessibility checklist for a person (15 minutes without a server, 30 more with one)

The tests check that names, roles, focus and contrast are there (`src/a11y.rs`). They cannot hear. This list is for what only a person can judge, with VoiceOver on a Mac (bead `mtl-0w0`). NVDA and Orca users can follow the same steps.

**Start.** Turn VoiceOver on with Cmd+F5. VO means Ctrl+Option. Put the mouse away. Write down what you hear when it is wrong, missing, said twice or too long. The times are estimates: nobody has done the list yet.

- **demo** steps: `MATTERLESS_DEMO=1 cargo run --features demo` opens the main window with made-up data. It sends nothing and gets no answers, so only what is marked "demo" can be tried there.
- **server** steps: a normal run (`cargo run`), signed in to a server where you may try things. The [test server](testing.md) on this Mac will do: `tools/testserver/server.sh up`, users `admin`, `alice` and `bob`. Step 1 needs only the form, no account.

1. **Sign-in form** (*server*; a run that is not signed in): Tab through it. Each box says its name; the password is not read out.
2. **Sidebar** (*demo*): Tab to a channel. It says kind, name, unread or mentions, muted. Shift+F10 opens the row's menu and VoiceOver reads the first entry. Esc closes it and you are back on the row.
3. **Messages** (*demo*): go to the list with VO+arrows. A message says who and what, once. Tab goes to its links and buttons. Go up past the top of the view: it scrolls and keeps reading.
4. **A new message** (*server*, and a second account that writes, for example in a browser): one in the open channel is read once, after what VoiceOver is saying, not over it. One in another channel is not read.
5. **Write** (*demo*): type in the message box, make a mistake, use the emoji picker (type a name, Enter). The box says what you type. A suggestion list for `@` says the chosen name as you press Down.
6. **A window** (*demo*): Cmd+, for Settings. Its title is said once, then the first control. Change a switch and a choice: the new state is said. Esc: you are back in the message box and VoiceOver says so.
7. **A question** (*demo*): on a channel in the sidebar, right-click menu (Shift+F10) > Leave channel. The title is said although nothing has the focus. Tab finds Cancel; Esc closes.
8. **Burn on read** (*server* with burn-on-read messages switched on, and a second account that sends you one): VoiceOver says only that it is one. Reveal it: the text is read. "Burn now" asks "Burn this message now?", which is said; Esc cancels. After its own "Burn now" button VO+arrows no longer finds the text.
9. **Admin console** (*server*, signed in as an administrator, with Settings > "Show the admin console preview" on): move in the Users table with the arrow keys. Each row says enough to know who it is. A repeated button, such as Revoke, says whose it is.
10. **Loss of connection** (*server*): turn Wi-Fi off (for the test server on this Mac, when no test run is using it: `tools/testserver/server.sh down`, then `up`). "Connection lost" is said once; when it is back, nothing repeats every few seconds.

**Without VoiceOver** (*demo*): do steps 2, 3 and 6 with the keyboard alone, once in a dark and once in a light theme and once with Extra large text. You can always see where the focus is.

Put the findings in bead `mtl-0w0`, and then change "What has been tested" in [help.md](help.md#accessibility).
