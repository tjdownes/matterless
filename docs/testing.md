# Testing

## What a test run may touch

A test run never touches what belongs to the person who runs it: files, keychain, clipboard, Dock, tray, login items, notifications, dictionary, URL
handler. Under `cfg!(test)` each of these is a scratch folder of the test process or does nothing:

| Area | In a test run | Where |
|---|---|---|
| Home, config, cache, Downloads, runtime and swept temp folder | `matterless-testuser-<pid>` in the temp folder, owner only; the next run removes those over a day old | `src/userdirs.rs` |
| Login item | written to the scratch folder; on Windows (registry) nothing | `autostart::set` |
| Pasted pictures, single-instance lock and port, own word list on Linux | in the scratch folder | `attach`, `instance`, `spell` |
| Settings file, keychain | nothing is read or saved | `Config::load`, `Config::save`, `store::storage` |
| System spell checker | not built into a test | `spell::open` |
| Clipboard | files on it are not read; a copy stays in egui's output (only eframe hands it on, and no test runs eframe) | `attach::clipboard_files` |
| File dialogs | as if closed | `attach::pick`, `files::download_as` |
| Notifications, Dock badge, tray icon, Linux session bus | nothing | `notify::show`, `desktop::set_badge`, `tray::build`, `launcher::bus` |
| Other programs (open, reveal), sign-in window | not started | `files::run_detached`, `signin_window::helper` |
| Updates | no request, download, sweep or install | `update::fetch`, `update_download::download`, `update_install::startup` and `finish` |
| `mattermost://` | only `main` takes the event, for its own process; the system-wide handler is what the installed app's `Info.plist` says | `url_handler::install` |

- `clippy.toml` refuses the usual calls that reach these (`dirs::…`, the keychain, a notification, a dialog, a tray icon, the clipboard) outside their one
  guarded place, so `tools/check.sh` and CI fail on a new one.
  It cannot refuse everything: `std::env::temp_dir`, `env::var("HOME")` and `Command::new` have too many good uses, so a review has to look at those. The tests in `src/userdirs.rs` check the guards, and that a whole session (sign in,
  save, copy, paste, download, start at login, sign out) changes nothing in the real folders
  and deletes nothing old there or in the temp folder.
- **A test that needs a path** uses `crate::userdirs` through the code it tests, or passes its own folder under `std::env::temp_dir()` with the process
  id in its name (`start_in`, `load_from`, `save_to` and `save_with` take one).
- **A test that needs a server** uses `testhttp::serve`; one that needs the app uses `demo::app` and `demo::frame`.
- Not guarded, because nothing is changed: the time since the last input (macOS) is read, and the sound device is opened by the ignored playback tests.

# Testing against a local Mattermost server

`cargo test` never needs a server. `src/testserver.rs` holds integration tests that drive the app's own client (`src/api.rs`), and
`src/admin/testserver.rs` ones for the Admin console's worker functions, against a throwaway Mattermost on this computer. They are `#[ignore]`d and not part of CI.

Run so far only against Mattermost 12.2.1 on an Apple Silicon Mac (the amd64 image under emulation starts in about 35 seconds).

## Use

Needs Docker with Compose, `curl`, `openssl` and `python3`.

```bash
tools/testserver/server.sh pull   # once: downloads the images (the only command that downloads anything)
tools/testserver/server.sh up     # start at http://127.0.0.1:18065 and seed it
tools/testserver/server.sh test   # restart the server (its data stays) and run the tests
tools/testserver/server.sh down   # stop, keep the data
tools/testserver/server.sh wipe   # stop and delete the data and passwords
```

- The images are `mattermost/mattermost-enterprise-edition:12.2.1` (amd64 only, about 1 GB; emulated, so slower, on an arm64 Mac) and
  `postgres:17`. With no licence file the server gives itself the free Entry licence, which scheduled posts and channel moderation need.
- The port is bound to 127.0.0.1 only, and the Compose project is `matterless-testserver`, so `wipe` removes nothing else.
- Seeded: `admin` (system admin), `alice`, `bob`, team `test`, channel `project`, three posts. Their random passwords are in
  `~/.matterless-testserver/seed.json`, the database's in `~/.matterless-testserver/env`: outside every checkout, because the one server is shared by all of them.
  `tools/check-secrets.sh` refuses to commit files with those names, and the script's `curl` calls never use a proxy.
- The tests run only with `MATTERLESS_TEST_SERVER` set (`server.sh test` sets it) and refuse any address other than
  `http://localhost` or `http://127.0.0.1`. They do not touch the keychain or the app's files (see "What a test run may touch").
- A run takes about 3 to 4 minutes; two of them are the wait for a refused sign-in to be believed.
- Tests share one session per user and run four at a time: many sign-ins at once count as failed attempts on the server and lock the account.
- Tests that change something server-wide (a setting, a role) run one at a time and put it back, also when they fail. The public link salt
  cannot be put back. Test channels and teams are archived and test users and
  bots deactivated at the end; the server keeps them like that until `wipe`. A run that was killed puts nothing back: if a later run then fails
  (for example `permission_defaults_and_reset`, which expects the server's default roles), `wipe` and `up`.
- Under emulation the server can crash or hang while Docker still calls it healthy (then every request times out). It holds its garbage
  collector back because of that and grows by about 1.3 GiB per run, so `test` restarts it first. Only one
  `test` runs at a time, whichever checkout it is started from.

## Covered

- **Messages:** sign in and out, send, edit, delete, threads, unread and mention counts, direct messages, live events; what was deleted and edited
  since a moment (as after being offline), and the edit history.
- **Live connection of another server** (`servers_live`): the first count; direct messages, mentions, `@channel` and replies in my threads raise it and
  are announced, chatter only for "all messages"; a muted channel and Do Not Disturb stay quiet (a mention in a muted channel counts); reading elsewhere lowers it; signing out and a wrong token
  end it. Collapsed reply threads on and off, my preference unset (the server answers 400), and statuses switched off (404).
- **Live connection of the server on screen:** a session revoked by an administrator brings the login page, for an open connection and a new one.
- **My account:** username, password, email, one session signed out, access tokens (create, disable, enable, expiry), multi-factor sign-in.
- **Teams:** invite link (new one, old one refused, join), members and search, team admin, description, member counts, archived channels.
- **Threads window:** unread and mention counts of a followed thread, mark read, mark unread from a reply, mark all read, follow and unfollow.
- **Drafts:** channel and thread drafts with priority and a file, edited and deleted, read from a second session.
- **Scheduled messages:** priority and burn-on-read are kept by the server's answer and by Send now, priority also by an edit, persistent notifications
  in a direct message; an edit of an old copy is refused; the burn-on-read message is opened and burned.
- **Files, emoji, bookmarks:** a channel's file list (only its own files, thumbnails, direct messages, a private channel, 51 files, none of an
  archived channel); custom emoji create, picture,
  react, delete, and the refusal for someone else's; bookmarks for links and files: add, edit, move, delete.
- **Admin, people:** create a user, edit, email verification, set password, system admin role, activate and deactivate, sessions (one and
  all), team membership and team admin, multi-factor removal; bots: create, edit, token, disable, enable.
- **Admin, teams and channels:** archive and restore, public and private, allowed domains, members and their admin role, from outside a private channel.
- **Admin, settings:** saving one setting changes only that one, an old copy is refused, settings set by the environment are locked; purge caches,
  reload the configuration, invalidate invites (only that the server accepts it), new public link salt (old links stop working), test the site URL,
  the file storage and email tests (that they fail with the server's reason), recycle database connections; every setting the pages list exists, except
  three theme settings of newer servers; four theme and app version settings changed and put back; the two
  LaTeX settings reach the app.
- **Admin, permissions and integrations:** a change to the members' role and a channel's moderation, both undone; the server's default roles are the
  app's defaults, and Reset to defaults leads back to them (bookmark and custom group permissions included); OAuth apps (provider off, create, edit,
  regenerate, delete, public client); counting and revoking access tokens that live too long; the "plugins are off" explanation; incoming webhooks
  (create, post through, edit, delete), outgoing webhooks (the token survives an edit, regenerate, delete), slash commands (create, run, regenerate, delete).

Every "old copy" case above checks that the app refuses to write over a change made since it read the object.

## Not covered

- Needs a licence that the free Entry one does not include: the delegated administrator roles (system manager, user manager, read-only admin;
  the server answers "Custom Permission Schemes not supported by current license"), so also what those roles may read, and team override schemes
  (creating one is a 501, which the app explains; that is all that is tested). Group-synced teams and channels need a directory server.
- Plugins: `compose.yaml` turns them off, so the list, enable, disable and remove are not tested.
- Not run: "revoke everyone" (it would sign the other tests out), a successful email or S3 test, the password reset email, how formulas look beside the web app,
  and the `null` answer of `/config/environment` (this server always has settings from its environment; a unit test covers it).
- The live connection of two real servers at once, notification clicks and the keychain.
- Delivery by the server's own schedule was checked once by hand, with priority and with burn-on-read: its job runs only every few minutes.
