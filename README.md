# matterless

A native desktop client for [Mattermost](https://mattermost.com), written in Rust with [egui](https://github.com/emilk/egui). It talks to your server's REST API and WebSocket directly and does not embed the web app.

Status: early (0.4.0). It covers sign-in (password with MFA, or a personal access token), channels and direct messages, live messages with a connection-lost banner, a Dock badge, unread badges with a new-messages line and mark as unread, threads, loading earlier messages, avatars, attached pictures, formatted messages (tables, task lists, code with copy, Show more) with color emoji, reactions, message priority with acknowledgements and burn-on-read messages, editing and deleting your own messages, desktop notifications, a quick switcher, message search, message links and jumping to a message, pinned and saved messages, a Threads list (threads you follow, follow and unfollow, unread count), favorite and muted channels, sidebar categories (the server's own, experimental option: fold, sort, custom categories, move), channel details (header, purpose, members, adding and removing people), browsing, creating, joining, leaving, archiving and restoring channels, renaming and converting public/private, group messages (a Direct Messages window with people search and recent conversations, from the sidebar, Cmd+Shift+K and the quick switcher), sending text and files (drop, a paperclip button, a pasted picture; files upload at once and show thumbnails; also in thread replies), a message box with icons, a Markdown formatting bar and a preview, saving and opening received files and a channel Files list, typing indicators, presence dots, a custom status and timed Do Not Disturb, a team menu (invite people, team settings, members), profile cards and editing your own profile, custom emoji in reactions and the picker, who reacted (hover), autocomplete (people, emoji, channels, slash commands), running slash commands and keyboard shortcuts. See [docs/help.md](docs/help.md) for how to use it. Videos show a poster frame and play in the window with sound. YouTube links get a preview card and play in place in the message list (macOS). Planned work (including channel roles) is tracked with beads (`bd list`, needs the maintainer's local beads database). Also: a Settings window with a light theme and text size, per-channel notification preferences, search operators, drafts, and a team rail with unread badges, join, create and leave. Almost none of this has been used against a real server yet: see CHANGELOG.md.

## Build and run

You need a recent stable Rust toolchain (1.96 or newer) and a C compiler (and `cmake` on some platforms), because the TLS library builds C code.

```bash
cargo run
```

Optional, for video poster frames and playback (needs FFmpeg, e.g. `brew install ffmpeg`; the app works without it):

```bash
PKG_CONFIG_PATH=/opt/homebrew/opt/ffmpeg/lib/pkgconfig cargo build -p video-helper
```

To run it as a normal Mac app (own icon and name in the Dock; Apple silicon with Homebrew in `/opt/homebrew`, FFmpeg installed):

```bash
tools/bundle-macos.sh && open target/bundle/matterless.app
```

The bundle claims the `mattermost://` scheme for every such link on that Mac (the official Mattermost Desktop uses it too). To undo it, set another default app for the scheme (for example `duti -s <bundle id> mattermost`) or delete the app; see [docs/help.md](docs/help.md).

Other commands:

```bash
MATTERLESS_NO_KEYCHAIN=1 cargo run   # never touch the system keychain (log in every time)
MATTERLESS_TOKEN_FILE=1 cargo run    # development only: keep the sign-in in a private file instead of the keychain
cargo test      # unit tests
cargo clippy    # lints
tools/audit.sh  # cargo audit and cargo deny (policy in deny.toml); CI (.github/workflows/ci.yml) runs tests, clippy -D warnings and these
MATTERLESS_DEMO=1 cargo run --features demo   # offline demo (the demo and screenshot variables exist only in builds with the `demo` feature; tools/screenshots.sh uses it) with fixture data (nothing is read from or written to your config or keychain)
```

To see the real layout without a server, run the demo and take a picture of it: see [docs/dev-screenshots.md](docs/dev-screenshots.md). The pictures in `docs/screenshots/` (a curated set, dark and light, under 3 MB; `SCENES="..." tools/screenshots.sh` makes any other scene) come from it:

[![Main window](docs/screenshots/main-dark.png)](docs/screenshots/main-dark.png)
[![Message formatting, light theme](docs/screenshots/rich-light.png)](docs/screenshots/rich-light.png)
[![Channels dialog](docs/screenshots/create-dark.png)](docs/screenshots/create-dark.png)
[![Delete confirmation, light theme](docs/screenshots/confirm-light.png)](docs/screenshots/confirm-light.png)

## Platforms

macOS is the supported platform. Windows and Linux are in progress (spec 072, phase 0): the app is being made to build and pass its tests there in CI, but nothing has been run on either yet. Differences already in place: videos do not play there (the FFmpeg helper only has a sandbox on macOS, so it stays off rather than run unprotected), links from outside the app (`mattermost://`) are macOS only, YouTube plays in the browser, and there is no Dock badge. Downloaded files get the Mark-of-the-Web on Windows (the `Zone.Identifier` stream) and the quarantine flag on macOS; on Linux there is no such flag, and a file is still only opened from the app when its name is on the allow-list and its content fits.

## Layout

| Path | What it is |
|---|---|
| `src/main.rs` | The window: the `App` state, start-up and sign-out, the shared helpers, `main_ui` (a short orchestrator of one frame) and the tests |
| `src/ui_frame.rs` | The start of a frame, the window-wide shortcuts, and `FrameActs`: what the panels ask for and pass to each other during a frame |
| `src/ui_rail.rs`, `src/ui_sidebar.rs`, `src/ui_thread.rs`, `src/ui_center.rs`, `src/ui_compose.rs` | The panels, in layout order: team rail, sidebar (head, lists, footer), thread panel, channel header and message list, message box |
| `src/ui_apply.rs`, `src/ui_windows.rs` | What a frame applies after drawing its panels (row actions, requests, pictures asked for, sidebar and header choices), and the modal windows drawn on top |
| `src/drain.rs` | `App::drain`: the receive loop, the gate that drops late events of a session that ended, and one line per event |
| `src/drain_session.rs`, `src/drain_posts.rs`, `src/drain_media.rs`, `src/drain_misc.rs`, `src/drain_windows.rs` | The event handlers by family: sign-in and session, posts and channels, pictures and uploads, presence and search, answers for windows and lists |
| `src/worker.rs` | The worker side: the REST worker thread (ordered commands inline), the bounded background pool for slow calls (`bg`), the signed-in session, and `handle` (one `Cmd` in, `Evt`s out) |
| `src/mediathreads.rs` | The picture, emoji and video threads of a session: one queue per kind, fetch with one retry, panic-safe decode |
| `src/post_view.rs` | Drawing a message: `PostView` (what the list and the thread panel hand over), `draw_post`, reaction chips, attachments, the hover quick bar, and the display cleaning of names |
| `src/sidebar.rs` | The sidebar: `sidebar_row` with its lead picture or icon and presence dot, section titles, the order of the four lists (`sidebar_lists`), which folded channels stay hidden |
| `src/widgets.rs` | Small shared widgets: the user's picture or coloured initials, day dividers, the labelled text field |
| `src/priority.rs` | Message priority, acknowledgements and burn-on-read: server capabilities, what a message is sent with, how a received post is classified, the tags, the composer buttons and popover |
| `src/posts.rs` | Pure helpers on post lists: merge fetched and live posts, apply live edits, deletes, reactions and replies, reaction tracking |
| `src/proto.rs` | The messages between threads: `Cmd` (UI to worker), `Evt` (worker and WebSocket to UI), `Key` (a picture to fetch) |
| `src/api.rs` | Mattermost REST and WebSocket client, data types |
| `src/markdown.rs` | Message formatting: markdown, emoji, safe links |
| `src/channels.rs`, `src/commands.rs`, `src/complete.rs` | Browse/create/join channels and the sidebar "+" menus; slash commands; `@` `~` `:` `/` completion |
| `src/picker.rs`, `src/pins.rs`, `src/profile.rs`, `src/threads.rs`, `src/unread.rs` | Emoji picker, pinned and saved windows (`src/savedlist.rs`: their search, filter and paging rules), profile card, threads view, unread line and counts |
| `url-handler/` | macOS open-URL Apple event receiver for `mattermost://` links (the only crate with unsafe code) |
| `src/extlink.rs` | accept rules and the pending slot for such links |
| `src/desktop.rs` | Dock badge text and setter (macOS), the rule for the connection banner |
| `src/notify.rs` | Desktop notifications, and the pure rules (`decide`) that turn a post, the channel's notify props and my global ones into "notify / mark unread / mention", with whole-word keyword matching compiled once |
| `src/notifprefs.rs` | Notification preferences: per-channel settings state, the "Notification preferences" dialog, saving to the server, applying the rules to live posts |
| `src/video.rs`, `src/video_proto.rs`, `video-helper/` | Video: the app side (sandboxed helper process, watchdogs, reply validation), the wire format, and the FFmpeg helper crate (poster frames and playback decoding) |
| `src/player.rs`, `src/audio.rs` | The in-window video player (clock, picture choice, seek bar) and the sound output (cpal, a ring buffer, volume) |
| `src/admin/` (`mod.rs`, `confirm.rs`, `pages.rs`, `perms.rs`) | Admin console preview shell (hidden unless Settings > Advanced turns it on) (spec 060): the left-menu window, permission gating from the server's roles, and the shared confirmation dialog; the pages come with their own beads |
| `src/boot.rs` | Start-up state machine (spec 068): splash while a saved sign-in is restored, never the login form |
| `src/attach.rs` | Attaching files: the shared checks, the early upload state of each file, thumbnails, the native file picker on its own thread, a pasted picture made into a PNG |
| `src/composer.rs`, `src/icons.rs`, `src/format.rs` | The message box (spec 062): file cards, text area or Markdown preview, the icon toolbar; painter-drawn icons; the pure Markdown-source edits of the formatting bar |
| `src/media.rs` | Safe decoding and sizing of pictures that come from the network (avatars, attached images) |
| `src/youtube.rs`, `src/webplayer.rs` | YouTube links: finding and validating video addresses, the preview card (thumbnail via the server's image proxy, else from `i.ytimg.com`), the in-place player and the player window, and the native web view (`wry`, macOS only) with its navigation allow-list |
| `src/embeds.rs` | Link previews from post metadata: lenient parsing, cleaning and caps, the server-proxy address for preview pictures, and the cards |
| `src/details.rs` | Channel details window: header, purpose, members, add and remove people |
| `src/categories.rs` | Sidebar categories from the server: parsing (bounded, hostile-safe), layout and sort modes, moves, the request bodies, the refetch state, the category header and the name dialog |
| `src/favorites.rs` | Favorite and muted channels: sidebar sections, mute rules, requests |
| `src/rowmenu.rs` | Sidebar row menus (hover "..."), section title menus, close conversation, mark category as read |
| `src/files.rs` | Received files (spec 054): hostile-name sanitising, saving to Downloads (never overwrites), opening with the system only for an allow-list of types, the channel Files window |
| `src/permalink.rs` | Message links: building, recognising links to this server, jumping to a message |
| `src/a11y.rs` | WCAG contrast math and its palette test, the shortcut list, screen-reader live-region helpers |
| `src/serverprefs.rs` | Account preferences kept on the server (read at sign-in, written from Settings) and my notification settings |
| `src/settings.rs` | Preferences (theme, clock, density, notifications), the dark and light palettes and the fixed-size Settings window |
| `src/store.rs` | Saved settings (config file, including unsent drafts) and the saved sign-in (OS keychain; optional development file) |
| `src/text.rs` | Hostile text: removes reordering and hidden characters from names and messages, keeping emoji joiners |
| `src/drafts.rs` | Drafts kept per channel and thread between switches and restarts (app side; the rules are in `store.rs`) |
| `src/linkguard.rs` | `@mention` and `~channel` clicks, and the question before opening a link that shows another address than where it goes |
| `tools/bundle-macos.sh` | Builds the macOS app bundle (icon, bundle id, helper inside; the build user's home path is removed from the binary) |
| `src/about.rs` | The logo inside the app (window icon, login screen) and the About window with the legal notices |
| `src/custom_status.rs` | Custom status (emoji, text, clear-after) and timed Do Not Disturb: parsing `props.customStatus`, expiry, end times, request bodies, the status dialog |
| `src/custom_emoji.rs` | The server's custom emoji: list, on-demand pictures with a bounded cache, name search |
| `src/teamdlg.rs` | The team menu's windows: Create a team, Invite people, Team settings, Manage members (pure rules with tests, one request type, geometry tests) |
| `src/teams.rs` | Teams like the desktop client: order (`teams_order`, read only), per-team unread and mention badges, open teams to join, leave, live team events (pure logic with tests) and the Join and Leave windows |
| `src/searchq.rs` | Message search, the pure parts: Mattermost search syntax read locally, request body, match highlighting (unicode-safe), recent-searches list |
| `src/recent.rs` | Recently used emoji (the quick bar), shared with the web app's preference |
| `src/emoji.rs`, `assets/emoji-names.tsv` | Emoji names the way Mattermost writes them (list from iamcal/emoji-data, MIT) plus GitHub and Unicode spellings |
| `assets/` | Bundled Inter font and the emoji name list, with their licenses; `assets/logo/` holds the logo and app icon files |
| `src/dm.rs` | The Direct Messages window: people search, 1 to 7 picks, recent conversations |
| `src/jumbo.rs`, `src/motion.rs` | Large emoji-only messages; the one place for motion (and Reduce motion) |
| `src/rowcache.rs` | Measured row heights and the cull for the long message lists |
| `src/perfbench.rs`, `src/demo.rs` | Developer tools: the headless frame-cost benchmark and its regression test; demo mode and the screenshot harness (`docs/dev-screenshots.md`) |
| `src/dialog.rs`, `src/kit.rs` | The dialog frame (title, close, body, footer, sizes) and the parts every window is made of; rules in [docs/design/design-system.md](docs/design/design-system.md), audit in [docs/design/dialogs-audit.md](docs/design/dialogs-audit.md) |
| `docs/` | User help and design notes |
| `specs/` | One spec per feature (`001-…` onward) |
| `.specify/` | Spec Kit: constitution, templates |
| `AGENTS.md`, `.codex/`, `.cursor/`, `.agents/` | Generated by `bd` and Spec Kit for AI coding agents; `.codex/hooks.json` and `.cursor/hooks.json` run `bd` automatically in those tools (`.claude/` is not tracked) |
| `.beads/` | beads: the task backlog (`bd ready`, `bd list`) |

The design mock-ups live in a design canvas; the main window follows them.

## How the app is built

The UI runs on the main thread. One worker thread makes the ordered network calls (send, edit, page loads), a pool of 6 threads with a bounded queue makes the slow or independent ones, one thread holds the WebSocket, and small threads fetch and decode pictures (avatars, attached images, emoji and videos each on their own, and a 3-thread pool for pictures from other sites). They talk to the UI over channels, so the UI never blocks on the network.

## Security notes

- Only `https://` servers are accepted (`http://` for localhost), so the password and token never travel in the clear.
- The password and MFA code are never stored. The session token (or personal access token) is kept in the OS keychain (or, only when you start the app with `MATTERLESS_TOKEN_FILE=1` for development, in an owner-only file); the settings file holds only the server address and username, and is readable by you alone (on macOS and Linux; the app creates its settings folder with owner-only access).
- Certificates are checked against the operating system's trust store (so a company CA installed on the computer works); there is no switch to ignore certificate errors.

## Branches

`main` is production; `next` is the development branch (the primary branch). Work happens on `feat/<topic>` or `fix/<topic>` branches cut from `next` and merged back into it. `next` is merged into `main` for releases.

## Project rules

See [.specify/memory/constitution.md](.specify/memory/constitution.md). In short: no secrets in plain files, a hostile review before every commit, docs updated in the same commit, and branches cleaned up.

## License

matterless is free software under the **GNU General Public License, version 3 or (at your option) any later version** (`GPL-3.0-or-later`). Copyright (C) 2026 TJ Downes. The full text is in [LICENSE](LICENSE).

In plain words: you may use it for any purpose, including at work, and you may change it and share it, provided that, when you distribute it or something built from it, you also release that under the GPL with its source code. Building this code into a product that you distribute and that is not GPL is not allowed under this license.

**Commercial licensing.** If you want to use this code in a product that is not released under the GPL, contact the author (GitHub: [tjdownes](https://github.com/tjdownes)) about a separate commercial license.

**Third-party parts.** The bundled fonts are Inter (SIL Open Font License, `assets/Inter-LICENSE.txt`) and, from egui's default fonts, Noto Emoji (SIL Open Font License) and Ubuntu-Light (Ubuntu Font Licence; their licence texts are in THIRD-PARTY-NOTICES.md); all are embedded as data; the emoji name list comes from iamcal/emoji-data under the MIT license (`assets/emoji-data-LICENSE.txt`). On macOS, YouTube playback uses the system web view (WKWebView) through the `wry` crate (MIT or Apache-2.0); the video itself is played by YouTube's own embedded player, which belongs to Google. The libraries matterless depends on keep their own licenses (almost all MIT or Apache-2.0). Files generated by third-party tools (`.specify/` from Spec Kit; `.beads/`, `AGENTS.md`, `.agents/` and the agent hook files from beads) belong to those tools and keep their own licenses; they are development aids, not part of the program.

**Not affiliated.** matterless is an independent, unofficial client. Mattermost is a trademark of its owner; this project is not endorsed by or connected with Mattermost, Inc.

### Licences of the parts, and the source offer

- [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) lists every library and bundled file in the program with its licence and the licence text; the About window shows it too (**Third-party licences**), and `tools/bundle-macos.sh` copies it and `LICENSE` into the app's `Resources` folder. Regenerate it with `tools/third-party-notices.sh` after any change to `Cargo.lock` (a unit test fails if a crate is missing).
- [docs/licence-audit.md](docs/licence-audit.md) judges whether each licence can be combined into a GPL-3.0-or-later work. The owner keeps the bundled fonts (Inter, Noto Emoji, Ubuntu-Light); the audit records the decision and the open risk.
- **Source offer for binary releases.** The corresponding source of a binary release is at https://github.com/tjdownes/matterless at the tag of that release (`git checkout <tag>`). On request to the author (see above), the source is also provided on a physical medium for the cost of making the copy, for three years after the release, as GPL section 6 allows. FFmpeg, used by the video helper, is installed separately and is not part of the download.

## Keeping secrets out of git

`.gitignore` covers the usual secret file names (`.env`, keys, certificates, `session.json`, `config.json`). `tools/check-secrets.sh` refuses a commit that stages such a file or a line that looks like a key, token or password; it runs from `.beads/hooks/pre-commit` and in CI (`--all`). Mark a reviewed false positive with `# secret-ok` at the end of the line. A secret that was ever pushed must be rotated, not only deleted.
