# Feature Specification: Open `mattermost://` links from outside the app (macOS)

**Status**: Implemented on macOS; Windows and Linux came with spec 072 (written, not run there).

Follow-up of spec 043 (FR-003, FR-004 and its Known limit).

## User story

A `mattermost://host/team/channels/name` or `.../pl/<id>` link in a browser or another app opens inside matterless, in the window that is already running or by starting the app, when `host` is the server you are signed in to.

## Requirements

- **FR-001** (`url-handler/`, a workspace crate, the only place with `unsafe`): `install(callback)` registers an `NSAppleEventManager` handler for `kAEGetURL` ('GURL','GURL') and calls the callback with each URL string. It runs in `main()` before the event loop and creates the shared `NSApplication` first (winit reuses it), so AppKit's own handler is already there and ours replaces it; installed later (in eframe's creation callback), the event of a launch by link had already gone to AppKit's handler and was lost. A no-op off macOS and on a second call.
- **FR-002** (`src/extlink.rs`, pure, tested): `accept` takes a link only if it is at most 2048 bytes, starts with `mattermost://` (any letter case) and has no control characters. `Pending` holds the one latest accepted link; a newer one replaces it, and it is forgotten after 5 minutes (`TTL`, clock injected in tests).
- **FR-003** (`App::open_external_links`, run from `logic`, so also while the window is hidden): drains the channel, queues accepted links (others are dropped), brings the window forward (un-minimise, focus, at most once per 5 s) for an accepted one, sets the status note "That mattermost:// link is too long or not valid." for a rejected one, and once signed in with the channel list loaded takes the pending link through `permalink::parse` and `open_link` (the path a click on such a link in a message uses). A link for another host, or one that does not parse, sets the status note `permalink::foreign_note`; nothing is ever passed to the system. Sign-out (including a session the server ended) forgets a pending link. The callback wakes an idle app with `request_repaint`.
- **FR-004**: `tools/bundle-macos.sh` already declared `CFBundleURLTypes` with the `mattermost` scheme (added in 0fbf855, although spec 043 FR-004 said the scheme was left out). This change adds the missing handler, so the registration now does something; it changes nothing in the bundle script.
- **FR-005**: `MATTERLESS_DEBUG=1` prints one line per event received, queued, rejected and handled (never the URL itself).

## Registering the scheme and undoing it

The bundle claims the scheme when macOS registers it (first launch from Finder, or `lsregister -f matterless.app`). The official Mattermost Desktop claims it too; macOS keeps one default per scheme, so when both are installed the default may stay where it was. To send a link to matterless anyway: `open -a matterless 'mattermost://…'`, or set the default with a tool such as `duti -s io.github.tjdownes.matterless mattermost`. To undo: set another default the same way, delete the bundle, or simply keep using the other app (a plain `cargo run` binary is not a bundle and never registers).

## Known limits

- Only verified on a real Mac session by launching the bundle by link and with the app already running, signed out (the link stays pending). Opening the channel after sign-in is covered by the shared `open_link` path and unit tests of the queue rules, not by a live server run.
- Only the signed-in server's links open; one server at a time.
