# Decisions

- Tray icon: the `tray-icon` crate on all three systems, not our own Win32/AppKit/D-Bus code. Why: no new `unsafe`, no GTK on Linux. Undo: drop the dependency and `src/tray.rs`.
- "Closing the window hides it" is its own switch, not implied by the icon. Why: someone may want only the unread icon. Undo: remove `close_to_tray` and use `tray`.
- The Dock icon stays while the window is hidden on macOS. Why: it keeps the badge and a way back. Undo: set the activation policy to accessory when hiding.
- Close to tray is disabled on Wayland. Why: a hidden window cannot be shown again there. Undo: change `tray::can_hide_windows`.
- A full-screen window only leaves full screen on the first close. Why: hiding it leaves an empty Space on macOS. Undo: remove that branch in `close_guard`.
- Start at login uses a LaunchAgent (not `SMAppService`), `reg.exe` (not a registry crate) and an autostart file. Why: no `unsafe`, no dependency, works unsigned. Undo: replace `src/autostart.rs`.
- Start at login opens the window normally, with no "start hidden" option. Why: not asked. Undo: add a flag to the startup entry and hide on the first frame.
- Both new switches and the login switch are per computer (config file), not server preferences.
- **Multi-server: one signed-in server at a time** (mtl-v69). Why: live connections to all would need every cache keyed by server; a new `App` per switch isolates them by construction. Undo/extend: the follow-up bead adds background connections.
- **The others are polled once a minute for unread** instead of no indication. Why: small, and asked for. Undo: drop `State::watch` in `src/servers.rs`.
- **Settings are shared by all servers**; drafts, searches and last channel are per server. Why: settings are mostly about this device. Server account preferences apply on each sign-in, so one a server never set keeps the last value. Undo: move `settings` into `store::Profile`.
- **One account per server address.** Why: the keychain entry is keyed by address already; changing it would sign existing users out.
- **Only a server you are not on can be removed**, and a switch is refused (not confirmed) when something typed would be lost. Why: smallest safe behaviour. Undo: `remove_server` and `switch_blocker`.
- **With more than one server, signing in to a new address keeps the old entry** (with one, it replaces it as before). Why: never drop a listed server silently.
# Decisions made without asking

- **Spell check uses the computer's checker, one backend per system (mtl-3e54).** What: macOS `NSSpellChecker` (safe calls), Windows `ISpellChecker` in a new crate `spell-win` (the unsafe code stays out of the app crate), Linux the installed Hunspell dictionaries through `spellbook` (MPL-2.0). Why: no dictionary to ship or keep up to date, the user's languages and learned words, nothing leaves the machine; the dictionary inside the `spellbook` package is licensed GPL version 2 only as far as its files say, so it is not used. Undo: revert the commit (`src/spell.rs`, `spell-win/`).
- **On by default, kept on this computer.** What: setting `no_spell_check`, not the account. Why: the official desktop app checks spelling by default and it is a per-computer choice. Undo: invert the default in `src/settings.rs`.
- **Add to dictionary writes to the system's dictionary on macOS and Windows.** Why: that is what other apps do, and words you already added count here. On Linux it is our own `dictionary.txt`. Undo: keep our own list in `Checker::learn`.
- **The `.deb` recommends `hunspell-en-us`.** Why: without a dictionary there is nothing to check with. Undo: `packaging/linux/build-deb.sh`.
- **One language on macOS.** What: the checker's automatic language identification is switched off (for this app only). Why: words are checked one at a time, and per-word guessing accepted "plese", "minuts" and "teh" (seen on this Mac). Undo: drop the `setAutomaticallyIdentifiesLanguages(false)` call; mixed-language support would need the text-range call, which is unsafe.
- **Dialog default focus (mtl-3ax)**: only a primary (non-destructive) footer button is focused on opening; destructive and secondary-only footers focus nothing. Why: Enter as the default action without ever deleting by a repeated Enter. Undo: `Parts::footer` in `src/dialog.rs`.
- **No default for some questions (mtl-3ax)**: `.no_default()` on the @all question, saving over someone else's message, the large-invitation question and server-sent interactive dialogs, joining a channel from a link, Send now, member role changes and mark-all-read. Why: they open from an Enter, can arrive while one types, or are costly to take back after a double Enter. Undo: remove the call.
- **Held keys (mtl-3ax)**: a dialog footer ignores repeated Enter and Space. Undo: the `retain` in `Parts::footer`.
- **Enter in a one-line `kit::Field` presses the footer's primary button (mtl-3ax)**: never a destructive one. Undo: `submits` in `src/kit.rs`.
- **One line changed in the vendored `egui_commonmark_backend` (mtl-3ax)**: a code block is named "Code" for screen readers. Undo: delete the line in `vendor/egui_commonmark_backend/src/elements.rs`.
# Decisions

- **One notices file for all platforms** (bead mtl-53n). Why: every installer and the About window already carry `THIRD-PARTY-NOTICES.md`; per-platform files would need packaging and `include_str!` changes for no legal gain (extra notices are harmless), and a column says which platform uses each crate. Undo: make `tools/third-party-notices.sh` write one file per entry of `SHIPPED`.
- **Licence files in subdirectories of crates are printed** (except under `tests/`). Why: they cover vendored code and data that is compiled in (aws-lc, ring's fiat, chrono-tz, regex-syntax's Unicode tables); printing a few that are not is harmless. Undo: restrict the walk to the crate root.
- **The staleness check lives in `tools/audit.sh`**, not in `tools/check.sh`. Why: it needs the crates of all platforms fetched (network); CI already runs audit.sh on every pull request. Undo: delete its last three commands.
# Judgement calls

- **Mute after a click (mtl-xd9):** for 10 s after the server accepts a mute or unmute, member lists do not override it (a list asked for earlier may arrive late). Chosen over request numbering for size. Undo: remove `FavState::settled`.
- **Profile names (mtl-k2v):** `first_name`, `last_name`, `nickname`, `position` are now cleaned as message text when they arrive (script joiners and direction marks stay, bidi overrides and controls go); every place that shows them cleans them again as a name. Undo: put `deserialize_with = "text"` back on those fields.
- **Unconfirmed sign-out (mtl-18m):** any logout failure except 401 (already ended) is shown on the sign-in screen; nothing is retried. Undo: drop `Evt::LogoutFailed`.
- **Custom emoji (mtl-0mw):** follow `emoji_added` and read the list again after a reconnect; no refresh triggered by unknown names (the two cover additions, and unknown names are attacker-chosen). Undo: remove `State::reread` and the `emoji_added` arm.
- **/leave (mtl-gkz):** already switched channel (the server's `goto_location` is followed), so only the command-list retry and a 30 s limit on a pending page were added; thread-box command notices stay above the channel box (left for a later bead).
# Decisions

- Minimum desktop app version is on the Web Server page, not Customization: the server guards it with the web server permission. Undo: move its line in `src/admin/config_fields.rs`.
- Brand image upload, salt regeneration and invite invalidation are not part of the settings pages: they are actions, not settings, and stay in mtl-b37.29 and mtl-b37.12. Undo: nothing to undo.
- The password page shows one plain sentence instead of copying the web console's error message. Undo: remove `password_rule`.

# Local test server (mtl-d32q)

- **Server 12.2.1, unlicensed enterprise image.** Why: newest release at the time; without a licence it takes the Entry licence, as the owner's server has. Undo: the tag in `tools/testserver/compose.yaml`.
- **`server.sh up` never downloads; `server.sh pull` does.** Why: a download needs the owner's permission. Undo: drop `--pull never`.
- **The tests live in `src/testserver.rs`, not `tests/`.** Why: the app is a binary crate. `scheduled::new_body` became `pub(crate)` for them. Undo: delete the file and its `mod` line.
- **Not in CI yet.** Why: it needs a 1 GB image and has only run on one Mac. Undo: add a job that runs `server.sh pull`, `up`, `test`.
- **Permission editor (mtl-b37.14):** only a curated list of permissions (`EDITABLE`, levels from the server's `permission.go`) can be ticked; the System Administrator role, `manage_system`, `manage_roles` and System Console permissions are never changed. Why: a tick at the wrong level would hand every member a server-wide right, and an untouched administrator can always undo. Undo: extend `EDITABLE` in `src/admin/schemes_edit.rs`.
- **Typed REMOVE only when guests or members lose rights**, and at most 40 changes per save (the dialog lists each one). Undo: `role_question` and `CHANGES_MAX`.
- **The ticks that were sent are dropped after every save, refused or not** (the other section keeps its own), and the server's values are read again. Why: after a partial or uncertain save old ticks could mislead. Undo: clear them only on `Ok` in `schemes::State::apply`.
- **Creating, assigning and deleting team override schemes left out** (licence-gated, not testable on the owner's server); filed as a bead. Undo: nothing to undo.
- **Guests can only be granted the web console's guest permissions** (`GUEST_GRANTS`); removal stays open. **Typed GRANT** when members get `manage_team`, `manage_team_roles`, `manage_channel_roles`, `promote_guest` or `demote_to_guest`. Undo: `GUEST_GRANTS` and `ROLE_GRANTS` in `src/admin/schemes_edit.rs`.
- Test and maintenance buttons sit under the settings of their page and need write permission for that page; the server makes the final check. Undo: `Action::on_page` in `src/admin/env_actions.rs`.
- A connection test sends the whole email or file settings section as the server just gave it, with the typed values over it (the server wants every field). Untyped secrets stay the server's mask, which the server replaces or refuses itself. Undo: `test_body`.
- File storage is tested with `/file/s3_test`, not `/file/test`: the old path also exists on older servers. Undo: one line in `env_actions::run`.
- The public link salt is made here (32 characters from the system's random numbers) and written with a settings patch, since the server has no endpoint for it. The server never shows it back, so success means the patch was accepted. Undo: remove `Action::NewSalt`.
- Only email invite invalidation and salt regeneration ask for a typed word (they cannot be undone); reload, purge and recycle ask with a warning. Undo: `.typed(...)` in `env_actions::ask`.
- **Deleted while offline (mtl-ndq):** the posts held when a reconnect asks for the page again are remembered; one of them newer than the answer is dropped. Deletions further back than one page are left (bead filed): a `?since=` catch-up is a larger change. Undo: pass an empty set to `reconcile`.
- **New direct message not listed (mtl-06t):** asked for twice more, only for direct and group messages (they are in every team's list; another team's channel never will be). Undo: set `UNKNOWN_RETRIES` to 0.
- **Failed pictures (mtl-g4e):** retried 3 times (30 s, 2 min, 10 min); not link pictures (a hostile link gets one try) and not video posters (up to 30 MB a try). Undo: empty `PICTURE_RETRY`.
- **DNS lookup (mtl-ciz):** 10 s limit, at most 4 abandoned lookup threads; only the WebSocket (REST calls have ureq's own timeouts). Undo: call `to_socket_addrs` directly in `wsproxy::tcp`.
- **Other servers live (mtl-l5zh): one WebSocket each, not a faster poll.** Why: a poll gives totals but no message to announce, and the connection is cheap. Measured (`idle_cost` in `src/servers_live.rs`, release, Apple silicon, 120 s idle): 20 connections used 0.02 s of CPU together (about 0.001 % of a core each), about 0.75 MB of memory each and no event for the window. That is over plain HTTP to a fake server in the same process, whose half is included; TLS buffers come on top and were not measured. Bounds per server: 1 thread, 500 channels' settings, 4 MiB for one message; the number of servers is what the owner lists, with no cap. Undo: restore `ask_loop` in `src/servers.rs`.
- **You show as online on every listed server while the app runs, and Away when idle.** Why: the server marks a connected user online and expects the activity report; without it you would turn Away while working. Side effect: the server sends no email notifications to someone online (`userAllowsEmail` in its source), and phone pushes set to away or offline stay quiet. Undo: skip the activity report for these connections in `ws_once` (connecting itself still shows you online).
- **Totals come from the server; a new message only raises them at once** and a recount follows (at most every 10 s). Why: counting here alone would drift. Undo: `RECOUNT_GAP`.
- **App-wide Alerts and level apply to every server**, on top of each server's own settings; settings are not per server. Undo: `servers_live::wanted`.
- **A click opens the message through the external-link path** (`mattermost://<server>/_/pl/<post>`). Why: it already waits for the sign-in, changes team and handles threads. If the switch is refused the click is dropped and the reason shown. Undo: `App::server_click`.
- **Every switch reconnects the other servers** (a switch builds a new `App`), so a message in that second or two raises the count but no notification. Undo: carry `servers.live` over, with a channel that outlives the switch.
- **At most 16 address lookups at once instead of 4.** Why: servers starting together were refused a lookup and waited 3 s or more. Undo: `LOOKUPS_MAX` in `src/wsproxy.rs`.
- **A channel whose settings cannot be read sends no notification** (asked again after 60 s, or when a busy server says). Why: it may be muted; the count still comes from the server. A failure to read my status or thread setting holds all of that server's notifications until it works. Undo: `Live::props_of`, `Live::load_me`.
- **At most 5 notifications in 10 s from one server.** Why: the server chooses channel ids, so the limit per channel does not bound it. Undo: `TOLD_MAX` in `src/servers.rs`.
- **Any 401 ends that server's connection** until you switch to it or restart, shown as "signed out" in the list. Undo: `Live::failed`.
- **The server's own list of who a message names counts as a mention** (groups, keywords with spaces); a reply in a followed thread notifies but is no mention, as the server counts it. Undo: `named` and `follows` in `Live::posted`.
- **Late answers of another server (mtl-krqj):** worker events get no server number: each `App` has its own channel, which dies at a switch, and `gate.admit` drops those of an older sign-in. What crossed was state the worker wrote around that channel, so the image proxy rule is now part of `Caps` and a picture's failure reason travels in `Evt::Picture`. Undo: revert the commit (do not bring back the statics).
- **Spell check at sign-out (mtl-n0x3):** the texts, checked words and suggestions go; words you chose to **Ignore** stay until you quit, as the help says. Undo: also clear `ignored` in `spell::forget`.
- **Secret check (mtl-o29h):** any file named exactly `env` or `seed.json`, or ending in `.env`, is refused, in every folder. Only `seed.json` is also in `.gitignore`: an `env` line there would hide a source folder of that name. Undo: `NAMES` in `tools/check-secrets.sh`.
