# Testing

## What a test run may touch

A test run never touches what belongs to the person who runs it: files, keychain, clipboard, Dock, tray, login items, notifications, dictionary, URL
handler. Under `cfg!(test)` each of these is a scratch folder of the test process or does nothing:

| Area | In a test run | Where |
|---|---|---|
| Home, config, cache, Downloads, runtime and swept temp folder | `matterless-testuser-<pid>` in the temp folder, owner only; the next run removes those over a day old | `src/userdirs.rs` |
| Login item | written to the scratch folder; on Windows (registry) nothing | `autostart::set` |
| Pasted pictures, single-instance lock and port, own word list on Linux | in the scratch folder | `attach`, `instance`, `spell` |
| Settings file, keychain | nothing is read or saved; offline copies are sealed with a fixed key | `Config::load`, `Config::save`, `store::storage`, `offline_key::key` |
| System spell checker | not built into a test | `spell::open` |
| Clipboard | files on it are not read; a copy stays in egui's output (only eframe hands it on, and no test runs eframe) | `attach::clipboard_files` |
| File dialogs | as if closed | `attach::pick`, `files::download_as` |
| Notifications, Dock badge, tray icon, Linux session bus | nothing | `notify::show`, `desktop::set_badge`, `tray::build`, `launcher::bus` |
| Other programs (open, reveal), sign-in window | not started | `files::run_detached`, `signin_window::helper` |
| Idle time from the Wayland desktop | not asked | `wlidle::idle` |
| The system's 12 or 24-hour clock | not read: the locale's name decides | `osprefs::read_clock` |
| Updates | no request, download, sweep or install | `update::fetch`, `update_download::download`, `update_install::startup` and `finish` |
| `mattermost://` | only `main` takes the event, for its own process; the system-wide handler is what the installed app's `Info.plist` says | `url_handler::install` |

- `clippy.toml` refuses the usual calls that reach these (`dirs::…`, the keychain, a notification, a dialog, a tray icon, the clipboard, the clock setting, the Wayland desktop) outside their one
  guarded place, so `tools/check.sh` and CI fail on a new one.
  It cannot refuse everything: `std::env::temp_dir`, `env::var("HOME")` and `Command::new` have too many good uses, so a review has to look at those. The tests in `src/userdirs.rs` check the guards, and that a whole session (sign in,
  save, copy, paste, download, start at login, sign out) changes nothing in the real folders
  and deletes nothing old there or in the temp folder.
- **A test that needs a path** uses `crate::userdirs` through the code it tests, or passes its own folder under `std::env::temp_dir()` with the process
  id in its name (`start_in`, `load_from`, `save_to` and `save_with` take one).
- **A test that needs a server** uses `testhttp::serve`; one that needs the app uses `demo::app` and `demo::frame`.
- Not guarded, because nothing is changed: the time since the last input and the system's accessibility settings are read (not over the Linux session
  bus or from the Wayland desktop), and the sound device is opened by the ignored playback tests.

# Testing against a local Mattermost server

`cargo test` never needs a server. `src/testserver.rs` holds integration tests that drive the app's own client (`src/api.rs`), or
the whole app without a screen (`Device` in `src/testserver/device.rs`), and `src/admin/testserver.rs` ones for the Admin console's worker functions, against a throwaway Mattermost on this computer. They are `#[ignore]`d and not part of CI.

Run so far only against Mattermost 12.2.1 on an Apple Silicon Mac (the amd64 image under emulation starts in about 35 seconds).

## Use

Needs Docker with Compose, `curl`, `openssl` and `python3`.

```bash
tools/testserver/server.sh pull   # once: downloads the images (the only command that downloads anything)
tools/testserver/server.sh up     # start at http://127.0.0.1:18065 and seed it (a new one takes 1 to 2 minutes until it is ready)
tools/testserver/server.sh test   # wipe the server, start a new one and run the tests (another 1 to 2 minutes)
tools/testserver/server.sh down   # stop, keep the data
tools/testserver/server.sh wipe   # stop and delete the data and passwords
```

`test` destroys anything made by hand on the test server, and a single test run directly with `cargo` does not hold `test.lock`: don't do either while a suite runs.

- The images are `mattermost/mattermost-enterprise-edition:12.2.1` (amd64 only, about 1 GB; emulated, so slower, on an arm64 Mac) and
  `postgres:17`. With no licence file the server gives itself the free Entry licence, which scheduled posts and channel moderation need.
- The port is bound to 127.0.0.1 only, and the Compose project is `matterless-testserver`, so `wipe` removes nothing else.
- Seeded: `admin` (system admin), `alice`, `bob`, team `test`, channel `project`, three posts. Their random passwords are in
  `~/.matterless-testserver/seed.json`, the database's in `~/.matterless-testserver/env`: outside every checkout, because the one server is shared by all of them.
  `tools/check-secrets.sh` refuses to commit files with those names, and the script's `curl` calls never use a proxy.
- The tests need `MATTERLESS_TEST_SERVER` (`server.sh test` sets it): without it, one asked for with `--ignored` fails. They refuse any address other
  than `http://localhost` or `http://127.0.0.1`. They do not touch the keychain or the app's files (see "What a test run may touch").
- A run (133 tests: 132 need the server, the last, `only_this_computer_is_accepted`, only has a name the filter picks up) takes about 16 minutes; two of them are the wait for a refused sign-in to be believed.
- Tests share one session per user and run four at a time: many sign-ins at once count as failed attempts on the server and lock the account.
- Tests that change something server-wide (a setting, a role) run one at a time (`global()`) and put it back, also when they fail. A change that
  other tests would feel (statuses off, a tiny file size limit, the members' role, required email checks) is made by a test that calls `alone()`: no
  other test runs from there to its end. The public link salt
  cannot be put back. Test channels (over 200 per run) and teams are archived and test users and
  bots deactivated at the end; the server keeps them like that until `wipe`, which `test` does first. It has to: after
  10,000 posts the free Entry licence hides the older ones (about five runs; `a_day_in_the_search_is_my_day` posts into the past, so run by
  itself on such a server it finds nothing). A run that was killed puts nothing back: changed settings and roles, installed plugins, a brand
  image and a saved SMTP password stay. Only `RestrictSystemAdmin` is switched off by the next `up`. After a killed run, `wipe` and `up` before running single tests.
- One test is a mail server itself (a port on 127.0.0.1 for as long as the tests run): the container reaches it as `host.docker.internal`, which
  Docker Desktop and Colima provide. With Docker on Linux that test fails (add `extra_hosts` to `compose.yaml` there).
- Plugins are on, but none runs until a test installs one, and only those that the image brings along (`/mattermost/prepackaged_plugins`): `compose.yaml` switches
  off automatic installation and the remote marketplace, so nothing is fetched. Each test removes its plugins at the end (saving a setting takes many
  seconds while several run); their entries in the server's settings stay until `wipe`.
- Two tests use `mmctl --local` through `docker exec`: for `RestrictSystemAdmin`, which no administrator can take back, and to see that a secret was stored.
- `compose.yaml` turns on the server's feature flag for weekly scheduled messages, which 12.2.1 leaves off.
- Under emulation the server can crash or hang while Docker still calls it healthy (then every request times out). It holds its garbage
  collector back because of that: its memory climbs to the 8 GiB target within about 5 minutes of a run and stays there (the container's limit is
  10 GiB), so `test` starts a new one. Only one `test` runs at a time, whichever checkout it is started from.
- If runs start failing by timeout, a different test or two each time and no error from the app, restart Docker (Colima or Docker Desktop, or the
  computer): on 2026-12-27 seven runs in a row failed so in a virtual machine that had been up for days, and after a reboot all 130 passed.

## Covered

What each row of the parity matrices is checked by, one by one: [server-coverage.md](server-coverage.md).

- **Everyday use, in the whole app on two or three devices** (`src/testserver/messages.rs`, `finding.rs`, `channels.rs`, `people.rs`, `everyday.rs`): a message sent, edited, deleted,
  pinned, saved, forwarded, marked unread, acknowledged, burned after reading, scheduled, sent again after a failure; reactions and an emoji of ours; threads followed
  and left; files up and down with the same bytes, one that the server refuses, a public link; the search operators and what a day is in Tokyo and Honolulu; channels
  made, found, joined, left, archived with the typed name, restored and changed in their details; conversations closed and back; favorites, mutes, read marks and
  categories on both devices; the question before `@channel`; profile, picture, status, Do Not Disturb; which messages are told; what was missed without a
  connection; teams made, joined by invitation, ordered, changed and left; links into another team; typing, older pages, link previews, the switcher, names offered while typing.
- **Admin console pages** (`src/admin/testserver/pages.rs`, by clicks): a user deactivated, activated, given a password, signed out and made an administrator with the typed name; a team and
  a channel changed on their pages; statistics and the log; one harmless setting of nearly every settings page saved, read back and put back, with everything else in the configuration unchanged.
- **Messages:** sign in and out, send, edit, delete, threads, unread and mention counts, direct messages, live events; what was deleted and edited
  since a moment (as after being offline, also in a channel that was empty before), and the edit history; what the server makes
  of an image's address with its image proxy on.
- **Channel management:** rename and web name (a taken one is refused), public and private, channel admin on and off, archive and restore, a
  group message made a channel with its messages, what a plain member and an outsider may not, and the live event.
- **Live connection of another server** (`servers_live`): the first count; direct messages, mentions, `@channel` and replies in my threads raise it and
  are announced, chatter only for "all messages"; a muted channel and Do Not Disturb stay quiet (a mention in a muted channel counts); reading elsewhere lowers it; signing out and a wrong token
  end it. Two servers at once (the two names of this computer, another account on each): each is announced for the right server, Do Not Disturb
  and signing out on one leave the other alone. Collapsed reply threads on and off, my preference unset (the server answers 400), and statuses switched off (404).
- **Live connection of the server on screen:** a session revoked by an administrator brings the login page, for an open connection and a new one.
- **My account:** username, password, email (also with a required confirmation), one session signed out, access tokens (create, disable,
  enable, expiry), multi-factor sign-in, turning it off myself.
- **Teams:** invite link (new one, old one refused, join), invitations by email, members and search, team admin, description, member counts,
  201 archived channels; a mention in a reply counts beside the team's icon with collapsed threads on and off.
- **Threads window:** unread and mention counts of a followed thread, mark read, mark unread from a reply, mark all read, follow and unfollow.
- **Drafts:** channel and thread drafts with priority and a file, edited and deleted, read from a second session; one written as burn-on-read
  elsewhere is known as such; two devices typing in one box at once lose nothing (words can come twice, bead mtl-zxa7).
- **Drafts between two whole apps** (`src/testserver/drafts.rs`; window code, worker and live connection of each, without a screen): changes in two
  places are merged; a send from one empties the other; a file goes along and is sent from the other; words taken out elsewhere a minute later
  can be restored, in the message box and the reply box; a quit with a write still out, and text typed without a connection; drafts in a settings file of 0.5.0 stay off the server until something is added to them. Burn-on-read: such a text is never a draft
  on the server, a draft made or sent burn-on-read elsewhere (both orders of the events, a crossing write, a reply) is plain neither there nor in
  the settings file, except text typed on in a draft that was deleted first: that is held back (the line above the box says so); switched on by the
  administrator, it is known after a reconnect.
- **Reading offline** (`src/testserver/offline.rs`, whole apps): with the connection cut a channel shows its saved copy, and the server's messages take
  its place; what was deleted or burned meanwhile, live or unnoticed, is not in the files, nor is a channel I was removed from or anything after
  signing out; a start without the server; another user sees nothing of the copy.
- **Scheduled messages:** priority and burn-on-read are kept by the server's answer and by Send now, priority also by an edit, persistent notifications
  in a direct message; an edit of an old copy is refused; the burn-on-read message is opened and burned. An edit
  keeps a weekly repeat; Send now posts nothing when the message is gone, and once when two devices send the same one
  (tried one right after the other, not at the same moment).
- **Files, emoji, bookmarks:** a channel's file list (only its own files, thumbnails, direct messages, a private channel, 101 files, of
  which this server lists 100, none of an archived channel); custom emoji create, picture, a moving GIF,
  react, delete, the refusal for someone else's, and the picker's recent ones on a second device; bookmarks for links and files: add, edit, move, delete.
- **Admin, people:** create a user, edit, email verification, set password, system admin role, activate and deactivate, sessions (one and
  all), team membership and team admin, multi-factor removal, password reset by email; two administrator roles at once (System admin and
  Custom group manager), one taken away, and who holds one on the System Roles page; bots: create, edit, disable, enable, change the owner, and of
  two tokens one disabled, enabled and revoked while the other keeps working.
- **Admin, teams and channels:** archive and restore, public and private, allowed domains, members and their admin role, from outside a private channel.
- **Admin, settings:** saving one setting changes only that one, an old copy is refused, settings set by the environment are locked; purge caches,
  reload the configuration, invalidate invites (a pending one stops working), new public link salt (old links stop working), test the site URL,
  the email test, the file storage test (on S3 against a stand-in in
  the test, which checks the request's signature: success with a typed and with the saved, masked secret; the server's reason when it fails; a test over
  30 seconds shown as failed), recycle database connections; every setting the pages list exists, except
  three theme settings of newer servers; four theme and app version settings changed and put back; the two
  LaTeX settings reach the app, which draws a formula of a real message; the plugin switches, each alone; GitLab sign-in is
  offered when the server has it (the offer only).
- **Admin, permissions and integrations:** a change to the members' role and a channel's moderation, both undone; the server's default roles are the
  app's defaults, and Reset to defaults leads back to them in all four columns (bookmark, custom group, playbook, run, agent and shared channel
  permissions included), and in that of playbook and run administrators; a permission the server does not know is refused; OAuth apps (provider off, create, edit,
  regenerate, delete, public client, one that registered itself); counting and revoking access tokens that live too long; incoming webhooks
  (create, post through, edit, delete), outgoing webhooks (the token survives an edit, regenerate, delete), slash commands (create, run, edit, regenerate, delete);
  the program at the other end (the test) is called with the token the page shows, before and after Regenerate, by a webhook's trigger words and by a command, and its
  answer is posted; a plain member neither sees nor changes them; a channel's web name that does not exist is refused.
- **Admin console pages** (`src/admin/testserver/console.rs`, mostly the whole app): 35 settings with a value the server refuses, each named as the reason, and one told beside its
  box until it is edited, with nothing saved; a saved SMTP password emptied, all other settings and secrets as before; the brand image uploaded, shown,
  given to the sign-in page, removed; the server's rate limit, web server mode and CORS origin change nothing until a restart, as the page's hint says; with `RestrictSystemAdmin` on, a
  setting that the server silently keeps is named and not told as saved, and the actions are refused; the `null` answer of `/config/environment` (what a plain user gets).
- **Plugins** (the same file): list, status, enable and disable with the status right at once, one that cannot start with its reason (Legal Hold needs a licence), remove
  with the typed name and install again from the image, all plugins off and on while the page is open, which plugins are named before login with and without the
  restriction, a plugin's slash command offered while it runs; Playbooks refuses a playbook and a run once the permission is taken away.
- **My account on several devices** (`src/testserver/account.rs`, the whole app two or three times): a custom status with an end from the window, cleared, from the recent ones, and its end, on both my
  devices and a colleague's; the time zone, saved, read back and followed; the account's theme as the web app writes it, drawn with at least 4.5:1; a muted category mutes its
  channels in both apps and on the server; a new secret for an access token (the old one refused at once), not offered to an app signed in with a token.
- **Sign-out** (`src/testserver/sign_out.rs`): the session is refused at once, and the next account on the same app sees no message, draft or name of the first.
- **Links, notification settings and what was missed** (`src/testserver/reading.rs`, the whole app): a link to a message far back in another channel loads the messages
  around it and shows it, one that arrives meanwhile is only counted, "Load newer messages" goes on to the newest without a gap, and Jump to latest goes
  straight there; a channel's notification level, mute and "Ignore @channel" from the dialog, read back from the server and seen by a second device; after a lost
  connection one summary with the new mentions, without the muted channel, an older mention and messages that name nobody; missed
  replies in a followed thread over two outages, each told once (`replies_missed_on_a_bad_connection_are_told_once`).
- **The Admin console's questions** (`src/testserver/admin.rs`, the whole app): team admin, an administrator role and the removal of the brand image
  are not sent before the word is typed and the button pressed, Enter in the box included.
- **What others change while I look** (`src/testserver/live.rs`, the whole app): people added to and removed from a channel, and my own role in it,
  in the open Channel details window; a custom status without an end and with the server's own emoji, drawn as its picture on two accounts;
  the server's sidebar categories as the default, and the app's own sections with them switched off.
- **Security window** (`src/testserver/security_window.rs`, the whole app): a browser and this app in the list, the browser signed out from it (its session
  is refused at once), then this app itself; both apps find that out on their own, within about a minute since they ask twice, and are back
  at the sign-in with nothing of the account left. A deleted access token stops working while another goes on.
- **Forms from integrations** (`src/interact/testserver.rs`; the whole app, and the test is the integration, which the container calls at
  `host.docker.internal`; the server's list of allowed internal addresses is put back): a form opened by a slash command and one opened by a button of a
  webhook's message; what arrives for every kind of field (number, check box, menus of people, channels and own choices, radio, group, grid, date, a time in another
  zone sent as UTC, files with `file_ids`, a folded section, empty lists for what was left empty) is compared with what the web app's source
  (12.2.1) builds; errors shown at the field and the form kept; a second step that sends the first one's values too; a menu of a message; a choice that
  changes the form and a menu looked up while it is open, both without the password; a button that opens a second form above, and the first one asked for again
  after it; the notice of a cancel, without values.

Every "old copy" case above checks that the app refuses to write over a change made since it read the object.

## Not covered

- Needs a licence that the free Entry one does not include: the delegated administrator roles (system manager, user manager, read-only admin, shared channel manager;
  the server answers "Custom Permission Schemes not supported by current license"), so also what those roles may read, and team override schemes
  (creating one is a 501, which the app explains; that is all that is tested). Group-synced teams and channels need a directory server.
- Plugins: signature checks, uploads, and a server with plugins of its own (not from the image).
- A restart in the middle of a run. Tried once by hand (2026-12-26): the rate limit, the web server mode and the CORS settings work after a restart, and the metrics settings at once.
- A cloud server (needs a cloud licence) and a server with no setting from its environment.
- "Revoke everyone" was run once by hand (2026-12-25; it would sign the other tests out): refused for a plain user, and it ends every session.
- Not run: a test against a real S3 service, how formulas look beside the web app, and a sign-in through a single sign-on service.
- Which entry of the sessions list is this app: the server does not say, and lists it as "Unknown/0.0", which the window shows as an unknown program (bead mtl-w0ka).
- Forms: the web app itself was not run beside it (its source was read), nor a form by a plugin or one that answers with a link to open.
- Two different servers at once (above it is one server under two names), notification clicks and the keychain.
- The key of the offline copies in the real keychain: making, reading, refusing and deleting it is tested with stand-ins only, so it is on the list to try by hand in [releasing.md](releasing.md).
- Delivery by the server's own schedule was checked once by hand, with priority and with burn-on-read: its job runs only every few minutes.
