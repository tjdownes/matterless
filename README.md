<p align="center">
  <img src="assets/logo/app-icon-256.png" alt="matterless logo: a dashed speech bubble" width="128">
</p>

<h1 align="center">matterless</h1>

<p align="center"><b>A fast, native desktop client for Mattermost, written in Rust.</b><br>
No Electron, no embedded web app: it talks to your server's REST API and WebSocket directly.</p>

<p align="center">
  <a href="https://github.com/tjdownes/matterless/actions/workflows/ci.yml"><img src="https://github.com/tjdownes/matterless/actions/workflows/ci.yml/badge.svg?branch=next" alt="CI status (next branch)"></a>
  <a href="https://github.com/tjdownes/matterless/releases"><img src="https://img.shields.io/github/v/release/tjdownes/matterless" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platform-macOS_%C2%B7_Windows_%C2%B7_Linux-lightgrey" alt="Platforms: macOS supported; Windows and Linux build and test in CI">
  <img src="https://img.shields.io/badge/rust-2024_edition%2C_1.96%2B-orange" alt="Rust 2024 edition, 1.96 or newer">
</p>

<p align="center">
  <a href="#get-matterless">Get it</a> &middot;
  <a href="#screenshots">Screenshots</a> &middot;
  <a href="#features">Features</a> &middot;
  <a href="#quick-start">Quick start</a> &middot;
  <a href="docs/help.md">User guide</a> &middot;
  <a href="#development">Development</a> &middot;
  <a href="CHANGELOG.md">Changelog</a>
</p>

> **Early software.** The maintainer has used it on macOS from the start, but only against one self-hosted Mattermost server (Entry edition), and automated tests run against a real Mattermost 12.2.1 server ([what they cover](docs/testing.md)). The Windows installer of 0.5.0 was installed and used by the maintainer; nothing newer has been tried by hand on Windows, and nobody has run the Linux packages by hand. Read what is not tested in the [changelog](CHANGELOG.md) before you rely on it. matterless is an independent, unofficial client; it is not made or endorsed by Mattermost, Inc.

## Why matterless

- **Native and small.** One Rust program drawn with [egui](https://github.com/emilk/egui): a stripped release binary of about 25 MB, a macOS `.app` of about 79 MB including the helper programs and the FFmpeg libraries (measured, see [Numbers](#the-numbers)).
- **Fast by design.** The UI thread never waits for the network: ordered requests go through one worker thread, slow ones through a bounded pool, the WebSocket and each sign-in have their own thread. An idle window with nothing uploading requests no repaint (a focused text box wakes it twice a second for the cursor). Frame cost is measured in a headless benchmark (budgets in [docs/audits](docs/audits/README.md)).
- **Careful with your data.** Sign-in token in the OS keychain, passwords never stored, certificates checked against the system trust store with no "ignore errors" switch, no telemetry, hostile text and files handled defensively (see [Security and privacy](#security-and-privacy)).
- **Free software.** GPL-3.0-or-later, with the dependency licences reviewed (the judgement calls, such as the bundled fonts, are in [docs/licence-audit.md](docs/licence-audit.md)).

## Screenshots

Made from the offline demo mode with fixture data (no real server); see [docs/dev-screenshots.md](docs/dev-screenshots.md).

| Dark | Light |
|---|---|
| [![Main window, dark](docs/screenshots/main-dark.png)](docs/screenshots/main-dark.png) | [![Main window, light](docs/screenshots/main-light.png)](docs/screenshots/main-light.png) |
| [![Message formatting, dark](docs/screenshots/rich-dark.png)](docs/screenshots/rich-dark.png) | [![Message formatting, light](docs/screenshots/rich-light.png)](docs/screenshots/rich-light.png) |
| [![Thread panel, dark](docs/screenshots/thread-dark.png)](docs/screenshots/thread-dark.png) | [![Settings, light](docs/screenshots/settings-light.png)](docs/screenshots/settings-light.png) |

## Get matterless

Installers are on the [GitHub Releases page](https://github.com/tjdownes/matterless/releases), since 0.5.0 (v0.4.0 has source code only). It is the only place binaries are published: anything else that claims to be a matterless binary is not from this project.

| Platform | Download | Install |
|---|---|---|
| macOS (Apple silicon only) | `matterless-<version>-arm64.dmg` | Signed and notarized. Open it and drag matterless to Applications. The FFmpeg libraries inside are built for macOS 26, so video and sound may not work on an older macOS (not tried). |
| Windows (x86_64) | `matterless-<version>-windows-x86_64.msi`, or the portable `.zip` | The `.msi` installs for your user and needs no administrator. **Neither file is signed, so SmartScreen warns**: choose **More info**, then **Run anyway**, after checking the file (below). |
| Debian, Ubuntu (x86_64, Ubuntu 22.04 or newer) | `matterless_<version>_amd64.deb` | `sudo apt install ./matterless_<version>_amd64.deb` |
| Other Linux (x86_64, glibc 2.35 or newer) | `matterless-<version>-x86_64.AppImage` | `chmod +x` it and run it. It needs FUSE 2; without that, add `--appimage-extract-and-run`. Single sign-on also needs your distribution's WebKitGTK 4.1. |

- **Check a download:** `SHA256SUMS` (macOS), `SHA256SUMS-windows` and `SHA256SUMS-linux` on the same page hold the checksums, for example `shasum -a 256 -c SHA256SUMS`.
- **mattermost:// links:** the app installed from the `.dmg` (and since 0.6.0 from the `.msi` or `.deb`) takes them over from the official Mattermost client; [how to give them back](docs/help.md#links-to-messages).
- **Updates:** 0.5.0 has no update check, so install 0.6.0 by hand. From 0.6.0 on, matterless looks for a new release about once a day and says so; the signed macOS app, the AppImage, a copy from the `.msi` and one from the `.deb` can fetch and install it when you ask, a portable or unsigned copy opens the download in your browser. This has been tested in parts, not yet with a real release ([details](docs/help.md#updates)).

### Build from source

You need Rust 1.96 or newer and a C compiler (the TLS library builds C code; `cmake` on some systems).

```bash
git clone https://github.com/tjdownes/matterless && cd matterless
git checkout next            # the development branch; main is the last release
cargo build --release        # the program: target/release/matterless
```

- **Video (optional, macOS only).** Poster frames and playback need FFmpeg and a helper program. The app works without it. Install it and build the helper with the release build:
  ```bash
  brew install ffmpeg pkgconf
  PKG_CONFIG_PATH=/opt/homebrew/opt/ffmpeg/lib/pkgconfig cargo build --release --workspace
  ```
- **PDF pages (optional, macOS and Linux).** A small sandboxed helper program draws them; `cargo build --release -p pdf-helper` puts it next to the app (`--workspace` above includes it). Without it a PDF only has Save and Open.
- **A macOS app.** On an Apple silicon Mac with Homebrew in `/opt/homebrew`, `tools/bundle-macos.sh` builds `target/bundle/matterless.app` (icon, bundle id, the video helper and the FFmpeg libraries it needs inside, copied from Homebrew), then `open target/bundle/matterless.app`. The bundle is **signed ad hoc**: it opens on the Mac that built it, but macOS blocks a copy on another Mac until you allow it in System Settings, Privacy and Security, Open Anyway. It is not notarized. It also takes over `mattermost://` links on that Mac (the official Mattermost Desktop uses the same scheme); see [docs/help.md](docs/help.md#links-to-messages).
- **Windows and Linux.** CI builds, lints and tests the app on Windows and Linux. Video and sound files are off on both, PDF pages on Windows. Linux build prerequisites are the apt packages in [`.github/workflows/ci.yml`](.github/workflows/ci.yml) (pkg-config, GTK 3, ALSA, xkbcommon, Wayland, OpenSSL, D-Bus and xcb development packages); Windows needs only the Rust MSVC toolchain. Expect to fix things; reports are welcome.

## Features

Features newer than the last release are listed under Unreleased in the changelog. Day-to-day use is described in the [user guide](docs/help.md); the full list of changes is in [CHANGELOG.md](CHANGELOG.md).

**Messaging**
- Live messages over WebSocket with a "Connection lost" banner, unread badges, a New messages line, mark as unread, Dock badge (macOS), taskbar badge (Windows) and launcher count (Linux), and the same count in the window title.
- Formatted messages: tables, task lists, code blocks with copy and a language label and syntax colours for common languages, LaTeX formulas where the server allows them (experimental, on by default; off: Settings > Display > Show LaTeX formulas (experimental). The library that reads them is young, so a separate small program with hard limits on memory and time draws them), images written in a message loaded on a click, Show more, large emoji-only messages, colour emoji.
- Reactions (with who reacted), custom emoji (shown as pictures in messages too; add and delete them from the emoji picker where your account may), emoji skin tones, recall of sent messages (Ctrl/Cmd+Up), edit and delete messages (your own; others' with the server permission), edit history of your own messages, threads, loading earlier messages, drafts that survive a restart (listed under Drafts in the sidebar) and follow you to your other devices (where the server allows it), scheduled messages (where the server is licensed for them: schedule, repeat every week, list, edit, reschedule, send now, delete), Recent mentions, `#hashtags` that search on click, and a BOT tag on bot and webhook posts (with the webhook's own name and picture when the server allows it).
- Message box with a Markdown formatting bar and preview, `@` `~` `:` `/` autocomplete, slash commands, bot cards with their buttons and menus, forms opened by integrations, and private "only visible to you" messages, files that upload as soon as you attach them (drop, paperclip, paste).
- Message priority with acknowledgements and burn-on-read messages (when your server offers them; a burn-on-read message loads no card or link pictures from other sites).

**Navigation**
- Quick switcher (Cmd+K), message search with Mattermost operators, links to messages that jump to the message (switching team, or asking before joining a public channel), forwarding a message (only a public channel's can leave it) and reminders about one, `mattermost://` links (macOS bundle), pinned and saved messages, channel bookmarks (licensed servers), a Threads list with All and Unreads tabs (Up / Down and Enter); with collapsed reply threads on, replies stay out of the channel.
- Favorites, mute, per-channel notification preferences, sidebar row and section menus, the server's sidebar categories (drag and drop to move channels and categories; can be switched off).
- Teams: rail with unread counts, create, join (open teams, or by invite link or code), leave, invite, team settings, members.
- Channels: browse (paged, as you scroll; all, public, private or archived; hide joined or archived; member counts; add members), create, join, leave, archive, restore, rename, make public or private, turn a group message into a channel, make channel admins, details with members, a Files list. Direct and group messages (2 to 7 people).

**Media and files**
- Pictures, WebP, animated GIFs and emoji, link preview cards (X links are looked up from your computer), YouTube cards that play in place (macOS).
- Video posters and playback with sound, and sound files (MP3, M4A, AAC, Ogg, Opus, WAV, FLAC), in a sandboxed helper process (macOS, needs FFmpeg).
- PDF pages in the app with zoom, search and copying text, drawn on request by a separate sandboxed program (macOS, Linux).
- Save and Open received files with an allow-list of types and a content check, with progress and Cancel; preview pictures (zoom; arrow keys for next and previous) and text files in the app; copy public links where the server allows them.
- A file browser per channel: a grid of pictures or a one-line list, search by name, filters by kind and sender, sort, a menu per file with **Go to message**, and saving several at once.

**You**
- Times in your account's time zone (automatic or chosen), presence dots, custom status, timed Do Not Disturb, profile cards (local time, last online, Add to channel; also from a DM row, the DM header and the quick switcher), editing your own profile (and picture), automatic Away when idle, desktop notifications that open their channel (not yet tried on Windows and Linux).
- A menu bar or tray icon with the unread badge, closing to it, and start at login (all off by default; the Windows and Linux parts are only built in CI).
- Dark, light and Mattermost's Denim, Sapphire, Quartz, Indigo and Onyx themes, custom colours pasted from a Mattermost theme, the theme set in your account (off by default), text size, Reduce motion, keyboard access and screen-reader names (checked by tests in every window, [not yet by a person with a screen reader](docs/a11y-checklist.md)), contrast checked against WCAG AA.

**Experimental or not finished**
- The Admin console preview (a full screen beside the team icons; Edition, Statistics, System Roles and Server Logs pages read-only; permissions, team override schemes and channel moderation can be changed; Users can also add and change accounts, team memberships and sessions; teams and channels can be changed; bot accounts, webhooks, slash commands, OAuth apps and installed plugins can be managed, server settings can be viewed and changed, and connection tests and maintenance actions (caches, config reload, database connections, email invites, public link salt, non-compliant tokens) run, each confirmed; the rest placeholders) is off by default.
- Several servers: add, rename, remove and switch between them from the button under the teams; each of the others keeps a live connection, so its unread messages and mentions show there and in the app badge, and direct messages and mentions raise a notification that names the server.
- Not supported yet: mobile-push settings per channel, SOCKS proxies, video and sound files outside macOS, PDF pages on Windows. The list is in [docs/help.md](docs/help.md#not-supported-yet).

## Quick start

1. [Install it](#get-matterless), or build and start it (`cargo run --release`).
2. Enter your server address (`https://` is added; plain `http://` only for `localhost`), your username and password, and the MFA code if you use one. Accounts that sign in with GitLab, Google, Office 365, OpenID or SAML use **Sign in with your browser (single sign-on)**, labelled **Single sign-on** on Linux (needs the packaged app; on Linux a window of the app; [how it works](docs/help.md#single-sign-on)), or a personal access token.
3. Leave **Stay signed in** on to be signed in automatically next time (the token goes to the OS keychain).

| Keys (Ctrl instead of Cmd on Windows and Linux) | Does |
|---|---|
| Cmd+K | Jump to a channel or person |
| Cmd+Shift+F | Search messages |
| Cmd+Shift+K | Start a direct or group message |
| Cmd+Shift+L | Browse and create channels |
| Cmd+Shift+S | Saved messages |
| Cmd+Shift+T | Threads you follow |
| Cmd+Shift+U | Filter the sidebar by unread (toggle) |
| Alt+Up / Alt+Down | Previous / next channel |
| Cmd+1 to Cmd+9, Cmd+Alt+Up / Down | Switch team; previous / next team |
| Cmd+[ / Cmd+] (Alt+Left / Right on Windows and Linux) | Back / forward through visited channels |
| Cmd+L | Cursor to the message box |
| Cmd+Shift+\ | React to the newest message |
| Cmd+Shift+I (Ctrl+Alt+I on Windows and Linux) | Channel details |
| Cmd+, (or Cmd+Shift+A) and Cmd+/ | Settings, and the list of shortcuts |
| Cmd+Shift+M | Recent mentions |
| Cmd+U | Attach files |
| Cmd+Shift+E | Emoji picker (Windows and Linux: outside text boxes) |
| Cmd+. and Shift+Up | Close or reopen the thread; reply to the newest message |
| Esc and Shift+Esc | Mark the channel read; mark everything in the team read (asks first) |

## Platforms

| Platform | Status |
|---|---|
| macOS (Apple silicon) | Supported; the platform matterless is developed and used on. Video, YouTube playback, notification clicks, Dock badge and `mattermost://` links work here. |
| Windows, Linux | Build, lint and tests pass in CI; the Windows installer of 0.5.0 was installed and used by the maintainer, Linux has never been run by hand. File handling has fallbacks (Mark-of-the-Web on Windows), a second launch hands its `mattermost://` link to the running app (one instance per user; the Windows MSI and the Linux desktop file register the scheme, which takes it from the official Mattermost client), clicking a notification opens its channel (Windows: while the banner is on the screen; Linux: where the desktop supports it), and the unread count shows on the taskbar or launcher. All of this is written and compiled but untried on real machines. Not available there: video and sound files, YouTube playback in the window, and PDF pages on Windows. |

## The numbers

Measured by [`tools/stats.sh`](tools/stats.sh) on 2026-12-30 at commit `9323f2df`. Run it to refresh them.

| What | Value |
|---|---|
| Lines of Rust (all crates of the project) | 119,393 in 233 files |
| Unit tests (`cargo test --workspace`) | 1,971 |
| Commits | 1,591 |
| Feature specs (`specs/`) | 80 |
| Crates in `Cargo.lock` (the project's own included; some only build on other systems) | 692 |
| Release binary (`target/release/matterless`, stripped) | 26 MB |
| macOS bundle (`tools/bundle-macos.sh`) | 79 MB |
| Screenshots (`docs/screenshots/`) | 34 |
| Known vulnerabilities (`cargo audit`, per the security audit in `docs/audits`) | none; 4 "unmaintained" notices (older releases have more on Linux: 0.6.2 RUSTSEC-2026-0752, 0.6.1 also -0740 and -0741, 0.6.0 also RUSTSEC-2026-0724; see the [changelog](CHANGELOG.md)); see [docs/audits](docs/audits/) |

## Security and privacy

- Only `https://` servers (`http://` for `localhost`). Passwords, MFA codes and secrets and newly created access tokens are never stored; the session or personal access token lives in the OS keychain. The settings file (`config.json`, with a spare copy without drafts and searches in `config.prev.json`) holds, **as plain text**, the server addresses and usernames, your settings, the ids of the team and channel you had open, while messages are kept for reading offline your user id on each server, your unsent drafts (also your earlier text of a draft that another device changed, until you restore or dismiss it, and a short fingerprint of the drafts the server holds) and your last 10 searches. Only your user account can read it (mode 0600 in a 0700 folder on macOS and Linux, your profile folder on Windows); programs you run, administrators and unencrypted backups can. Keeping drafts and searches there can be switched off in Settings > Advanced, and text typed with Burn on read on is never in it. Separately from that file, drafts are synced with your account on the server when it allows that (on by default; Settings > Advanced > Sync drafts with the server). Beside it, `forget.json` holds the addresses of servers whose saved sign-in is still to be deleted from the keychain (never the sign-in). Two explicit development opt-ins exist: `MATTERLESS_TOKEN_FILE=1` (an owner-only file) and `MATTERLESS_NO_KEYCHAIN=1` (nothing stored).
- Single sign-on happens in your own browser (macOS, Windows) or in a sign-in window that is a separate process (Linux); the app never sees your password. A sign-in link is accepted only while you are waiting for it, for the same server and with that attempt's random value. On Linux the sign-in code is never on a command line; Google refuses that window. With the browser (macOS, Windows), Mattermost's design leaves limits: whatever program is registered for `mattermost://` receives the one-time code, and someone who learns the attempt's random value can try to sign you in to their account (login CSRF). See the [help](docs/help.md#single-sign-on).
- **Messages are not kept on disk** unless you switch on **Keep recent messages on this computer for reading offline** (Settings > Advanced, off by default). That copy is encrypted (AES-256-GCM) with a key that is only in the OS keychain, in files that only your user account can read (mode 0600 in 0700 folders on macOS and Linux, your profile folder on Windows, whose access rights the app does not check); without the keychain there is none. It is bounded, never has burn-on-read messages or files, and is deleted when you sign out, switch it off, or after 14 days without the server (by the app, so not before it is started again) ([user guide](docs/help.md#reading-offline)).
- Certificates are checked against the operating system's trust store (a company CA works); there is no switch to ignore errors.
- **No telemetry, no analytics.** The app contacts your Mattermost server. It also contacts other sites, which then see your IP address but never your token, and, apart from your server's own sign-in service, not your server or name. The [user guide has the full table](docs/help.md#what-matterless-contacts-and-when) with every case and its switch. **By itself**, all on by default:
  - the **update check** (about once a day: `github.com` and its download host; Settings > Advanced > Check for updates);
  - **links to posts on X** shown on screen (`publish.x.com`, so X learns which post; Settings > Advanced > Ask X for previews of its links);
  - the **thumbnail of a YouTube link** from `i.ytimg.com`, when your server's image proxy is missing or fails (Settings > Display > Website link previews);
  - on a server **without an image proxy**, the pictures of link previews, linked pictures, bot cards and webhooks, from their own sites (Settings > Advanced > Load link pictures straight from their sites…), and pictures from the hosts you put on your own always-load list (empty at first).

  **Only when you click or start it:** images written in a message (unless their host is on that list), **Load directly**, the YouTube player (YouTube and Google pages, which may include ads and tracking), single sign-on (your server's sign-in service) and installing an update.
- Hostile text is cleaned (reordering and hidden characters), links that show one address but open another ask first, received files are never executed, video and sound decoding runs in a sandboxed helper with limits on memory and processor time, and a PDF is read only after you press Preview, by a separate program in a sandbox with a memory and time limit (macOS: `sandbox-exec`; Linux: seccomp, and Landlock where the kernel has it). LaTeX formulas are drawn by a separate program of the same kind, without a press. Video and sound are off on Windows and Linux and PDF pages on Windows, because there is no sandbox for them there yet; on Windows the formula program has limits only, and nothing keeps it from your files or the network if a formula took it over.
- Regular audits (hostile review of every branch; Ponytail, security and performance audits per release) are written down in [docs/audits](docs/audits/README.md). `tools/audit.sh` runs `cargo audit` and `cargo deny`; `tools/check-secrets.sh` keeps secrets out of git, in the pre-commit hook and in CI.

## Development

```bash
cargo build                    # the app and the program that draws formulas (cargo run alone does not build that one)
cargo run                      # start the app
cargo test --workspace         # unit tests
tools/testserver/server.sh up  # local Mattermost for the ignored integration tests (docs/testing.md)
cargo clippy --all-targets --workspace -- -D warnings
tools/audit.sh                 # cargo audit and deny, notices up to date (needs: cargo install cargo-audit cargo-deny)
tools/stats.sh                 # the numbers above
MATTERLESS_NO_KEYCHAIN=1 cargo run   # never touch the keychain (log in every time)
MATTERLESS_DEMO=1 cargo run --features demo   # offline demo with fixture data; see docs/dev-screenshots.md
```

- **Branches.** `main` is production, `next` is development and the primary branch. Work on `feat/<topic>` or `fix/<topic>` cut from `next`; changes reach `next` through a pull request. `next` is merged into `main` only for a release, after a review of the release diff.
- **Process.** Features are specified with [Spec Kit](.specify/memory/constitution.md) (`specs/`), tasks live in [beads](https://github.com/gastownhall/beads) (`bd ready`). AI agents: read [CLAUDE.md](CLAUDE.md). Docs, `docs/help.md` and the changelog change in the same commit as the code; every change gets a hostile review before it is committed.
- **Parity with the Mattermost web app.** What is built and what is missing, per area: [everyday client](specs/073-client-parity/parity-matrix.md), [left panel](specs/069-left-panel-parity/parity-matrix.md) and [admin console](specs/060-admin-console/parity-matrix.md); search and settings have their own specs ([047](specs/047-search-parity/spec.md), [059](specs/059-settings-parity/spec.md)).
- **CI** (`.github/workflows/ci.yml`; macOS, Windows and Linux): secret scan, a check for unused dependencies, tests, clippy with warnings denied, release build and a check that demo variables are absent from release builds; `tools/audit.sh` (cargo audit and deny, third-party notices up to date) runs on macOS only. Locally, `tools/check.sh` (the same clippy and tests) runs from the pre-commit and pre-push hooks. `tools/check-docs.sh` (what a merge leaves twice or outdated in the documents) runs there and in CI.
- **Architecture.** The UI runs on the main thread. One worker thread makes the ordered network calls, a pool of 6 threads per session the slow or independent ones (2 of them only for what you are waiting for), one thread holds the WebSocket (and one more for each other server you stay signed in to), and small threads fetch and decode pictures, emoji and video. They talk over channels, so the UI never blocks on the network.

<details>
<summary><b>Project layout</b> (what each source file is)</summary>

| Path | What it is |
|---|---|
| `src/main.rs` | The window: the `App` state (most of it in one struct per topic, kept in the topic's file: `App::comp`, `App::pics`, `App::drafts`…), start-up and sign-out, the shared helpers, `main_ui` (a short orchestrator of one frame); its tests are in `src/tests.rs` |
| `src/autocomplete.rs` | The suggestion list over a message box (`App::comp`): its keys, its answers from the server, and putting a choice into the text |
| `src/pics.rs` | The pictures the app holds (`App::pics`): textures and animations with their memory caps, what is asked for, team icons |
| `src/navigate.rs` | Opening, closing and stepping through channels, threads and teams, and remembering the last ones |
| `src/navkeys.rs` | The keys for moving around (team, history, message box, react, details) and the list of visited channels |
| `src/ui_frame.rs` | The start of a frame, the window-wide shortcuts, and `FrameActs`: what the panels ask for and pass to each other during a frame |
| `src/ui_login.rs` | The sign-in page and its single sign-on part, with the answers to it |
| `src/ui_rail.rs`, `src/ui_sidebar.rs`, `src/ui_thread.rs`, `src/ui_center.rs`, `src/ui_compose.rs` | The panels, in layout order: team rail, sidebar (head, lists, footer), thread panel, channel header, channel intro and message list, message box |
| `src/ui_apply.rs`, `src/ui_windows.rs` | What a frame applies after drawing its panels (row actions, requests, pictures asked for, sidebar and header choices), and the modal windows drawn on top |
| `src/viewers.rs` | The question before a message is deleted or overwritten, and what opens, closes and places the video player and the YouTube player |
| `src/away.rs` | Reads my idle time (system-wide on macOS, Windows, GNOME, KDE and Wayland desktops with `ext-idle-notify`, the last through `src/wlidle.rs`; else this window's) for the live connection to tell the server, so my dot turns Away and back |
| `src/drain.rs` | `App::drain`: the receive loop, the gate that drops late events of a session that ended, and one line per event |
| `src/drain_session.rs`, `src/drain_posts.rs`, `src/drain_media.rs`, `src/drain_misc.rs`, `src/drain_windows.rs` | The event handlers by family: sign-in and session, posts and channels, pictures and uploads, presence and search, answers for windows and lists |
| `src/worker.rs`, `src/worker/run.rs` | The worker side: the REST worker thread (ordered commands inline), the bounded background pool for slow calls (`bg`), the signed-in session, and `handle` (one `Cmd` in, `Evt`s out); `run.rs`: what each command does, one function per family |
| `src/mediathreads.rs` | The picture, emoji and video threads of a session: one queue per kind, fetch with one retry (rate limits waited out), panic-safe decode |
| `src/preview.rs` | The file viewer: pictures with zoom and arrow keys, plain text preview with caps, public links |
| `src/post_view.rs` | Drawing a message: `PostView` (what the list and the thread panel hand over), `draw_post`, reaction chips, attachments, the hover quick bar, and the display cleaning of names |
| `src/sidebar.rs` | The sidebar: `sidebar_row` with its lead picture or icon and presence dot, section titles, the order of the four lists (`sidebar_lists`), which folded channels stay hidden |
| `src/widgets.rs` | Small shared widgets: the user's picture or coloured initials, day dividers, the labelled text field |
| `src/priority.rs` | Message priority, acknowledgements and burn-on-read: server capabilities, what a message is sent with, how a received post is classified, the tags, the composer buttons and popover |
| `src/outbox.rs` | Optimistic send: messages the server has not confirmed, their pending rows with Retry and Delete |
| `src/posts.rs` | Pure helpers on post lists: merge fetched and live posts, apply live edits, deletes, reactions and replies, reaction tracking |
| `src/proto.rs` | The messages between threads: `Cmd` (UI to worker), `Evt` (worker and WebSocket to UI), `Key` (a picture to fetch) |
| `src/api.rs`, `src/api/` | Mattermost client: requests (`api.rs`), files and pictures (`media.rs`), the WebSocket (`live.rs`), data types (`types.rs`) |
| `src/markdown.rs`, `src/highlight.rs` | Message formatting: markdown, emoji, safe links; syntax colours for more code block languages |
| `src/channels.rs`, `src/commands.rs`, `src/complete.rs` | Browse/create/join channels and the sidebar "+" menus; slash commands and "only visible to you" messages; `@` `~` `:` `/` completion; bot cards in `src/cards.rs`, their buttons and menus and integrations' forms in `src/interact.rs` (what a form may hold: `src/forms.rs`; its drawing: `src/forms_ui.rs`) |
| `src/bookmarks.rs` | Channel bookmarks: the bar, its dialog and requests |
| `src/picker.rs`, `src/pins.rs`, `src/profile.rs`, `src/threads.rs`, `src/unread.rs` | Emoji picker, pinned and saved windows (`src/savedlist.rs`: their search, filter and paging rules), profile card, threads view, unread line and counts |
| `url-handler/` | macOS open-URL Apple event receiver for `mattermost://` links, and the hook that lets the app hold a quit (one of three crates with unsafe code that are linked into the app; the helper programs have some too) |
| `taskbar-badge/` | Windows taskbar overlay badge (`ITaskbarList3`), icon drawn in code; Windows idle time and accessibility settings (also unsafe code) |
| `src/spell.rs`, `spell-win/` | Spell check in the message, reply and edit boxes: the computer's own checker (macOS, Windows; the third crate with unsafe code) or its Hunspell dictionaries (Linux) |
| `src/extlink.rs` | accept rules and the pending slot for such links |
| `src/desktop.rs` | Badge text, window title and the setter for the app icon (Dock, Windows taskbar, Linux launcher), the rule for the connection banner |
| `src/security.rs` | My account's security: password, email, username, multi-factor, signed-in sessions and personal access tokens |
| `src/recall.rs` | Ctrl+Up / Ctrl+Down: bring back the messages sent from a box |
| `src/wsproxy.rs` | The live connection through a web proxy (`CONNECT`, with the usual verified TLS to the server inside) |
| `src/tray.rs`, `src/autostart.rs` | The menu bar or tray icon and closing the window to it; start at login |
| `src/launcher.rs` | Linux launcher count over D-Bus (`com.canonical.Unity.LauncherEntry`), and questions to the desktop's services; safe Rust on zbus |
| `src/instance.rs` | Windows and Linux: one instance per user (file lock plus a token-guarded loopback port); a second launch hands its link over and exits |
| `src/notify.rs` | Desktop notifications, and the pure rules (`decide`) that turn a post, the channel's notify props and my global ones into "notify / mark unread / mention", with whole-word keyword matching compiled once |
| `src/missed.rs` | What arrived while the connection was down: the counts from before, what was found, and the one summary text |
| `src/notifprefs.rs` | Notification preferences: per-channel settings state, the "Notification preferences" dialog, saving to the server, applying the rules to live posts |
| `src/video.rs`, `src/video_proto.rs`, `video-helper/` | Video: the app side (sandboxed helper process, watchdogs, reply validation), the wire format, and the FFmpeg helper crate (poster frames and playback decoding) |
| `src/admin/` (`mod.rs`, `confirm.rs`, `pages.rs`, `perms.rs`, `list.rs`, `users.rs`, `actions.rs`, `teams.rs`, `channels.rs`, `spaces.rs`, `stats.rs`, `charts.rs`, `checks.rs`, `system_roles.rs`, `hooks.rs`, `hooks_ui.rs`, `reports.rs`, `schemes.rs`, `schemes_edit.rs`, `schemes_team.rs`, `member.rs`, `accounts.rs`, `accounts_ui.rs`, `config.rs`, `config_fields.rs`, `config_ui.rs`, `brand.rs`, `env_actions.rs`, `crud.rs`, `oauth_apps.rs`, `plugins.rs`, `screen.rs`) | Admin console preview shell (hidden unless Settings > Advanced turns it on) (spec 060): the screen in place of the chat with its layout and leaving rules (`screen.rs`, spec 075), permission gating from the server's roles, and the shared confirmation dialog; the Users page (list, search, filters, detail) is `users.rs` and the confirmed changes to a user are `actions.rs` (their teams and sessions drawn by `member.rs`), bots, new users and signing everyone out are `accounts.rs` (requests) and `accounts_ui.rs` (pages), webhooks and slash commands are `hooks.rs` (requests) and `hooks_ui.rs` (pages), the Teams page (server-paged list, search, detail) `teams.rs` and the Channels page (the same, with type and archived filters) `channels.rs`, with their members and confirmed changes in `spaces.rs`; the Edition and License and Statistics pages are `stats.rs` (its daily bar charts `charts.rs`, the Workspace Optimization checks `checks.rs`), the Server Logs page with its downloads and the user report export `reports.rs`, the Permissions page `schemes.rs`, with changes to roles (playbook and run member roles included) and channel moderation in `schemes_edit.rs` and team override schemes in `schemes_team.rs`; the OAuth apps page is `oauth_apps.rs` and Plugin Management `plugins.rs`; what these two share with the bot, webhook and slash command pages (one confirmed change at a time, the box that shows a new secret once) is `crud.rs`; the server settings pages are a table (`config_fields.rs`) drawn by `config_ui.rs`, with reading, masking, diffing and saving in `config.rs`, the test and maintenance actions in `env_actions.rs` and the brand image in `brand.rs` (Plugin Management draws its server-wide settings the same way, above its list); what the three list pages share (state and stale-answer rules, search box, table, pager, detail sheet) is `list.rs`; the other pages come with their own beads |
| `src/pdf.rs`, `src/pdf_view.rs`, `src/pdf_text.rs`, `src/pdf_proto.rs`, `pdf-helper/` | PDFs in the viewer: asking the helper (one answer at a time, limits), the panel (zoom, search, selection, cache), a page's text, what app and helper agree on; and `matterless-pdf`, the program that draws a part of a page or reads the text, in a sandbox (macOS, Linux; its unsafe code is the memory cap, the crash handler and the lock-down) |
| `src/player.rs`, `src/audio.rs` | The in-window player for videos and sound files (clock, picture choice, seek bar) and the sound output (cpal, a ring buffer, volume) |
| `signin-helper/`, `src/signin_window.rs` | The Linux sign-in window (WebKitGTK, its own process) and the app's side of it; which address is the server's answer is one rule for both (`signin-helper/src/answer.rs`) |
| `src/sso.rs` | Single sign-on: the server's services, the per-attempt random value, the check of the returning `mattermost://` link |
| `src/servers.rs`, `src/servers_live.rs` | Several servers (spec 077): the list, switching, renaming, removing; and the live connection of each server that is not on screen (unread totals, notifications) |
| `src/boot.rs` | Start-up state machine (spec 068): splash while a saved sign-in is restored, never the login form |
| `src/attach.rs` | Attaching files: the shared checks, the early upload state of each file, thumbnails, the native file picker on its own thread, a pasted picture made into a PNG; what the picker hands back and the running of uploads |
| `src/composer.rs`, `src/icons.rs`, `src/format.rs` | The message box (spec 062): file cards, text area or Markdown preview, the icon toolbar; painter-drawn icons; the pure Markdown-source edits of the formatting bar |
| `src/media.rs` | Safe decoding and sizing of pictures that come from the network (avatars, attached images) |
| `src/youtube.rs`, `src/webplayer.rs` | YouTube links: finding and validating video addresses, the preview card (thumbnail via the server's image proxy, else from `i.ytimg.com`), the in-place player and the player window, and the native web view (`wry`, macOS only) with its navigation allow-list |
| `src/social.rs` | X post previews from its oEmbed service (hostile replies: plain text only) |
| `src/embeds.rs` | Link previews from post metadata: lenient parsing, cleaning and caps, the server-proxy address for preview pictures, and the cards |
| `src/details.rs` | Channel details window: header, purpose, members, add and remove people |
| `src/categories.rs` | Sidebar categories from the server: parsing (bounded, hostile-safe), layout and sort modes, moves, the request bodies, the refetch state, the category header and the name dialog |
| `src/favorites.rs` | Favorite and muted channels: sidebar sections, mute rules, requests |
| `src/rowmenu.rs` | Sidebar row menus (hover "..."), section title menus, close conversation, mark category as read |
| `src/files.rs` | Received files (spec 054): hostile-name sanitising, saving to Downloads (never overwrites) or where the save dialog says, opening with the system only for an allow-list of types, "Save all" |
| `src/files/browser.rs` | The channel's file browser (spec 078): grid and list, search, filters, sort, the menu of a file, selection; only the lines in view are drawn |
| `src/forward.rs` | Forwarding a message (what may go where) and reminders about one |
| `src/permalink.rs` | Message links: building, recognising links to this server and the others of the list, jumping to a message |
| `src/around.rs` | The messages around a linked one, when it is too far back to page to |
| `src/a11y.rs` | WCAG contrast math and its palette test, the shortcut list, screen-reader names and live regions, a test that every control in the demo scenes has a name |
| `src/serverprefs.rs` | Account preferences kept on the server (read at sign-in, followed live, written from Settings), the theme set there, and my notification settings and time zone |
| `src/custom_theme.rs` | Custom colours: reads a pasted Mattermost theme or the account's, derives the palettes, contrast warnings |
| `src/settings.rs` | Preferences (theme, clock, density, notifications), the theme palettes and the fixed-size Settings window |
| `src/offline.rs`, `src/offline_dir.rs`, `src/offline_key.rs`, `src/offline_ui.rs` | The saved copy of recent messages for reading offline (spec 079): the files, their bounds and what may never be written; their folders; their encryption; and when it is written, shown and replaced |
| `src/store.rs` | Saved settings (config file, including unsent drafts) and the saved sign-in (OS keychain; optional development file) |
| `src/text.rs` | Hostile text: removes reordering and hidden characters from names and messages, keeping emoji joiners |
| `src/history.rs` | Earlier versions of my edited messages, and my rights over other people's messages in a channel |
| `src/draftsync.rs` | Drafts shared with the server: what travels which way, the order of versions, nothing of burn-on-read |
| `src/merge3.rs` | The three-way merge of a draft changed on two devices, by lines and words; when in doubt it keeps both texts, so a part can come twice |
| `src/drafts.rs` | Drafts kept per channel and thread between switches and restarts (app side; the rules are in `store.rs`), and the sidebar's Drafts and Recent mentions entries |
| `src/scheduled.rs` | Scheduled messages: the server calls, the sidebar list and the schedule, edit and confirm windows |
| `src/botpost.rs` | Bot and webhook posts: the `props` behind the BOT tag and the overridden name and picture |
| `src/massmention.rs` | The question before `@all`, `@channel` or `@here` in a channel with more than 5 members (and how a mention is recognised) |
| `src/linkguard.rs` | `@mention`, `~channel` and `#hashtag` clicks, and the question before opening a link that shows another address than where it goes |
| `tools/bundle-macos.sh` | Builds the macOS app bundle (icon, bundle id, helper inside; the build user's home path is removed from the binary) |
| `src/about.rs` | The logo inside the app (window icon, login screen) and the About window with the legal notices |
| `update-core/` | The signed update manifest, shared by the app and `update-tool`: parse, ed25519 verification, version rules, URL allow-lists (spec 072) |
| `src/update_download.rs`, `src/update_install.rs` | Download an offered update, check its signed size and sha256, and (signed macOS app, AppImage) replace the running copy and restart, with rollback, or hand it to Windows Installer (MSI) or the system's installer (`.deb`) |
| `update-tool/` | Maintainer tool (not in the app): `keygen`, `manifest`, `sign`, `verify` for `latest.json`; `tools/make-manifest.sh` wraps it for a release |
| `src/update.rs`, `src/update_ui.rs`, `src/update_key.rs` | The update check (network, schedule, key guard), its banner and About lines, and the compiled-in public key (the maintainer's public key; the all-zero placeholder switches the check off) |
| `src/dates.rs` | Time zones (the computer's, asked anew, and named ones from the rules inside the app) and what a clock shows when it is changed for summer time |
| `src/custom_status.rs` | Custom status (emoji, text, clear-after) and timed Do Not Disturb: parsing `props.customStatus`, expiry, end times, request bodies, the status dialog |
| `src/latex.rs`, `src/latex_proto.rs` | LaTeX formulas in messages: finds them, has each drawn once by `latex-helper`, a bounded cache; what the two say to each other |
| `src/helper.rs`, `src/helper_proto.rs` | A long-lived helper process that does risky work: started when needed, one request at a time, ended when it takes too long, restarted at most 5 times a minute. Not tied to formulas |
| `latex-helper/` | The program `matterless-latex`: parses, lays out and paints formulas (RaTeX, KaTeX fonts) with hard limits on memory, time and open files (`src/limits.rs`). Also the sandbox it shares with `pdf-helper` (`src/sandbox.rs`), the capped heap it shares with it (`src/heap.rs`) and the closing of inherited files all helpers share (`src/inherited.rs`); its unsafe code is in these four |
| `src/helper.sb` | The macOS sandbox profile of all helper programs |
| `vendor/ratex-parser` | The LaTeX parser (MIT) with tighter limits for hostile text; the changes are in its README |
| `vendor/egui_commonmark` | The Markdown viewer (MIT or Apache-2.0) with one change: table columns follow their alignment |
| `src/custom_emoji.rs`, `src/emoji_admin.rs` | The server's custom emoji: list, on-demand pictures with a bounded cache, name search, pictures in message text; the window that adds and deletes them |
| `src/teamadd.rs` | The tab Add people of Invite people: search, pick, the question, who was added or refused |
| `src/teamdlg.rs` | The team menu's windows: Create a team, Invite people, Team settings, Manage members (pure rules with tests, one request type, geometry tests) |
| `src/teams.rs` | Teams like the desktop client: order (`teams_order`, drag to reorder), per-team unread and mention badges, open teams to join, leave, live team events (pure logic with tests) and the Join and Leave windows |
| `src/search.rs` | The "Search messages" window: the box and its suggestions, recent searches, results and their keys |
| `src/switcher.rs` | The quick switcher (Ctrl/Cmd+K): channels, direct messages and people by name |
| `src/searchq.rs` | Message search, the pure parts: Mattermost search syntax read locally, request body, match highlighting (unicode-safe), recent-searches list |
| `src/recent.rs` | Recently used emoji (the quick bar), shared with the web app's preference |
| `src/emoji.rs`, `assets/emoji-names.tsv` | Emoji names the way Mattermost writes them (list from iamcal/emoji-data, MIT) plus GitHub and Unicode spellings |
| `assets/` | Bundled Inter font and the emoji name list, with their licenses; `assets/logo/` holds the logo and app icon files |
| `src/dm.rs` | The Direct Messages window: people search, 1 to 7 picks, recent conversations |
| `src/jumbo.rs`, `src/motion.rs` | Large emoji-only messages; the one place for motion (and Reduce motion) |
| `src/osprefs.rs` | The system's reduced-motion, text-size and 12/24-hour settings |
| `src/rowcache.rs` | Measured row heights and the cull for the long message lists |
| `src/sync.rs` | Locking a mutex that a panicked thread left behind |
| `src/userdirs.rs`, `clippy.toml` | The user's folders, a scratch copy in a test run, and making an owner-only folder; the calls that are refused elsewhere ([docs/testing.md](docs/testing.md)) |
| `src/testhttp.rs` | Tests: the one small HTTP server |
| `src/testserver.rs` | Ignored integration tests against a local Mattermost ([docs/testing.md](docs/testing.md)) |
| `src/perfbench.rs`, `src/demo.rs`, `src/demo_off.rs` | Developer tools: the headless frame-cost benchmark and its regression test; demo mode and the screenshot harness (`docs/dev-screenshots.md`), and what stands in for it in a release build |
| `src/dialog.rs`, `src/kit.rs` | The dialog frame (title, close, body, footer, sizes) and the parts every window is made of; rules in [docs/design/design-system.md](docs/design/design-system.md), audit in [docs/design/dialogs-audit.md](docs/design/dialogs-audit.md) |
| `src/tether.rs` | The Tether look of a dialog: the thing acted on stays lit, with a line to the card; where the card goes |
| `docs/` | User help and design notes |
| `specs/` | One spec per feature (`001-…` onward) |
| `.specify/` | Spec Kit: constitution, templates |
| `AGENTS.md`, `.codex/`, `.cursor/`, `.agents/` | Generated by `bd` and Spec Kit for AI coding agents; `.codex/hooks.json` and `.cursor/hooks.json` run `bd` automatically in those tools (`.claude/` is not tracked) |
| `.beads/` | beads: the task backlog (`bd ready`, `bd list`) |

The design mock-ups live in a design canvas; the main window follows them.

</details>

## Roadmap

- **Installers and updates** (epic `mtl-ff4v`, [spec 072](specs/072-installers-and-updater/spec.md)): signing the Windows files, and trying the update with a real release and on Windows and Linux.
- **Admin console** pages (today Edition and License, Site and Team Statistics, Workspace Optimization, Users, Teams, Channels, Bot Accounts, Server Logs, Permissions, System Roles, webhooks and slash commands, OAuth apps, plugins, and the server settings with their test and maintenance actions; only user accounts, teams, channels, permissions, bots, webhooks, slash commands, OAuth apps, plugins and settings can be changed so far; the rest are placeholders).
- **More server testing.** The maintainer uses it with one self-hosted Entry-edition server, and automated tests run against Mattermost 12.2.1 with the free Entry licence ([docs/testing.md](docs/testing.md)). Still to confirm: other versions and editions, and the features that need a paid licence (delegated administrator roles, team override schemes, group-synced teams and channels).
- The open work is tracked in beads (`bd list`) and the longer list of gaps is in [docs/help.md](docs/help.md#not-supported-yet).

## Contributing

Bug reports and feature requests are welcome as [issues](https://github.com/tjdownes/matterless/issues). Pull requests with code from others are not accepted for now: [CONTRIBUTING.md](CONTRIBUTING.md) says why.

## Licence and third-party notices

matterless is free software under the **GNU General Public License, version 3 or (at your option) any later version** (`GPL-3.0-or-later`). Copyright (C) 2026 TJ Downes. The full text is in [LICENSE](LICENSE). You may use, change and share it; if you distribute it or something built from it, you must release that under the GPL with its source. For use in a product that is not released under the GPL, contact the author ([tjdownes](https://github.com/tjdownes)) about a separate commercial licence.

- **Parts.** [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) lists every library and bundled file with its licence text; the About window shows it too, and every installer (dmg, deb, AppImage, MSI, zip) carries it. It covers the macOS, Linux and Windows builds. Regenerate it with `tools/third-party-notices.sh` after any change to `Cargo.lock`; `tools/audit.sh` (CI) fails when the checked-in copy is stale. [docs/licence-audit.md](docs/licence-audit.md) judges whether each licence combines into a GPL-3.0-or-later work.
- **Fonts and data.** Inter (SIL Open Font License, `assets/Inter-LICENSE.txt`) and, from egui's default fonts, Noto Emoji (SIL OFL) and Ubuntu-Light (Ubuntu Font Licence) are embedded as data; the program that draws formulas carries KaTeX's fonts (SIL OFL) and the one that draws PDF pages the Foxit fonts (BSD). The emoji name list comes from iamcal/emoji-data (MIT, `assets/emoji-data-LICENSE.txt`). The logo (`assets/logo/`) is an original work under the same licence and is not Mattermost's logo. Open point: the FSF regards the SIL OFL and the Ubuntu Font Licence as GPL-incompatible as licences for programs; the fonts are embedded as data and kept by the owner's decision, also in the published installers ([docs/licence-audit.md](docs/licence-audit.md)).
- **YouTube** playback on macOS uses the system web view through the `wry` crate (MIT or Apache-2.0); the video is played by YouTube's own embedded player, which belongs to Google.
- **FFmpeg**, used by the video helper, is not part of the source. A development build uses Homebrew's copy; `tools/bundle-macos.sh` copies Homebrew's FFmpeg libraries (a GPL-3.0-or-later build with x264 and x265, plus ten more libraries) into the macOS app bundle; the owner's decision (2026-12-20) is to ship that build with notices and a source offer. Their licences and texts are in [THIRD-PARTY-FFMPEG.md](THIRD-PARTY-FFMPEG.md) and the written offer of their source (upstream URLs and checksums, FFmpeg's configuration, how to rebuild or replace them) is [SOURCE-OFFER.md](SOURCE-OFFER.md); both are generated by `tools/ffmpeg-notices.sh`, are inside the app (Resources) and the dmg (`Licenses` folder), and the source archives are attached to the release ([docs/licence-audit.md](docs/licence-audit.md)).
- Files made by third-party tools (`.specify/` from Spec Kit; `.beads/`, `AGENTS.md`, `.agents/` and the agent hook files from beads) keep their own licences; they are development aids, not part of the program.
- **Source offer.** The source of a binary release is at https://github.com/tjdownes/matterless at that release's tag. On request to the author, it is also provided on a physical medium for the cost of the copy, for three years after the release, as GPL section 6 allows.
- **Not affiliated.** Mattermost is a trademark of its owner; this project is not endorsed by or connected with Mattermost, Inc.

## Acknowledgements

[egui](https://github.com/emilk/egui) and eframe for the UI, [Mattermost](https://mattermost.com) for the server and its open API, [FFmpeg](https://ffmpeg.org) for video, [Inter](https://rsms.me/inter/) for the typeface, [iamcal/emoji-data](https://github.com/iamcal/emoji-data) for emoji names, and [beads](https://github.com/gastownhall/beads) and [Spec Kit](https://github.com/github/spec-kit) for planning.
