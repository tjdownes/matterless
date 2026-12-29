# Security audit 11, 2026-12-28

Read-only audit of `next` at `134387ff`. Scope: everything merged since audit 10 (`git diff a5bfea04..134387ff`), mainly the offline message cache (spec 079), the file browser (spec 078), the D-Bus change, formulas on by default, the "Burn now" question, the updater changes and the drafts hold; plus the files audit 10 lists as not read. No workflow file changed. Model: `claude-sonnet-5-6`.

Threat model: as in audit 10 (server and everything it sends, integrations, preferences, update manifest, other local users and programs, a TLS-inspecting gateway), plus what is now new: files of the offline copy that somebody else wrote or changed.

**0 P1, 0 P2, 2 P3, 6 Info.** I found no way for a server, message, file name or size, or planted cache file to run code, write outside the chosen folder, read or forge the offline copy without the key, get a burn-on-read message onto the disk, or burn or delete a message without the question.

Tools:
- `tools/audit.sh`: passed (exit 0). cargo audit: 691 dependencies against 1,698 advisories, five ignores (four "unmaintained" and RUSTSEC-2026-0724, Info 2); cargo deny: advisories, bans, licenses, sources ok; third-party notices up to date.
- `tools/check-secrets.sh --all`: passed (exit 0).
- `cargo test --workspace` (macOS, no keychain): passed (1,916 passed, 0 failed, 190 ignored, among them those that need a server).

## P3

### 1. The offline copy of a channel stays when I am removed on a server that is not on screen
- **Where:** `src/servers_live.rs:225-234` (the background connection ignores `ChannelMember`); `specs/079-offline-cache/spec.md`, rule 4 and Known limits (`:69` names only deleted and edited messages).
- **Scenario:** two servers, the switch on. I am removed from a private channel on server B (or it is archived) while server A is on screen. B's copy of the channel stays. If I switch to B while it cannot be reached, the channel is listed and its saved messages are shown. It goes at the next switch or sign-in that gets B's channel list, or after 14 days. These are messages I could read before.
- **Smallest fix:** add the case to Known limits and narrow rule 4. To close it instead: on `ChannelMember(user, _, Some(channel), true)` for me or everybody, the background connection sends the server and channel id, and the app pushes `Place::retain(|c| c.id != channel)` for that profile.

### 2. In the offline copy a webhook message carries the name of the account that made the webhook
- **Where:** `src/offline.rs:58-71` (`Saved` keeps only `bot`, so `Saved::post` sets `from_bot` alone); live view: `src/botpost.rs:45-48`.
- **Scenario:** the server allows username overrides. An integration posts as "deploy-bot" through a webhook that an administrator made. Online it shows "deploy-bot BOT"; in the saved copy it shows the administrator's name with BOT. Whoever has the webhook address can so put text under that person's name in the copy.
- **Smallest fix:** `Saved` gets `#[serde(default)] webhook: bool`, and `Saved::post` adds `*(posted by a webhook)*` as it does for left-out attachments.

## Info

1. **Formulas are now on by default, also on Windows where the helper has no sandbox** (`mtl-2aon`, open; `src/settings.rs:295`, `docs/decisions.md` 2026-12-27). Message text is now parsed there by a process with memory, process and time limits only. The owner decided this knowingly; the setting and the decision say so. No new bead; `mtl-2aon` is worth more than before.
2. **RUSTSEC-2026-0724 (zbus 5.19, Linux) is accepted** for the tray, the saved sign-ins and the screen-reader bridge. The app's own D-Bus use is on 6.9, and `deny.toml` bans an unpatched 6.x. A program of the same user can cut those connections; closing to the tray now checks that the icon still answers (`src/tray.rs:61-80`, known limit for Flatpak and Snap written there).
3. **"Save all" has no bound of its own on the total** (`src/files/browser.rs`, `src/files.rs` `save_all`). Up to 5,000 files of at most 100 MB each; the size on screen is what the server claims. It needs a hostile server and the user's click, "Cancel all" and sign-out stop it, and each file goes through the same safe name, download mark and burn-on-read check as a single save.
4. **What the offline copy does not protect against is written down and unchanged by this audit:** another program of the user can ask for the key, older files can be put back, Windows owners and access rights are not checked, names, sizes and times are plain, and a message deleted or edited while not connected stays until the channel is loaded again. A server's retention rules send no event, so the same holds for what they remove.
5. **The unused ignores in `deny.toml`** (RUSTSEC-2026-0192, -0370, -0371, -0372) still match nothing for cargo deny, as in audits 8 to 10. No bead.
6. **Carried, not re-checked:** `mtl-rp1r` (Apple signing secrets outside the `release` environment, P2) is still open. I did not query GitHub.

## What held up

- **Offline copy, what is written:** only through `Saved::of`, an allow-list of four message types; anything with `expire_at`, `read_duration` or recipients is refused, so a revealed burn-on-read message is taken out, not saved. No files, cards, previews, reactions, drafts, token or email. Off by default, not synced from the server, and only with "Stay signed in" and a keychain.
- **Encryption:** AES-256-GCM, a random nonce per write, server folder, user folder and file name authenticated; one random key, only in the keychain and memory. No key means nothing is written or shown.
- **Files:** read with a size limit, no link followed, owner checked (Unix), `deny_unknown_fields`, ids, counts, server, user and channel checked; anything else is deleted. Names go through the server's readers. File names are a hash or a checked id behind a prefix. Folders are checked before every write and delete; a link is unlinked, never followed.
- **Removal:** delete, edit and burn events change the files; leaving a channel or team, sign-out, an ended or refused session, removing or replacing a server and switching off delete; what waits for the key is bounded and ends in deleting the account's copy. The age limit is 14 days since the server last answered.
- **Start without a connection:** only when the server counts as unreachable (`api::is_unreachable`: I/O, timeout, DNS, connection, 5xx; never a 401) and there is a copy; the token goes out only over verified TLS as before; an account that turns out to be another one is signed out. A copy fetches nothing from other sites, cannot be edited, marks nothing as read.
- **File browser:** names cleaned and bounded at parse, cut in the middle so the extension shows; a click only previews, plays or opens a menu; "Open" stays behind the allow-list; burn-on-read files cannot be selected or saved; 5,000 rows at most. The new temporary names add a counter and keep the pattern the sweep knows.
- **Burn now:** asks first, Enter alone does nothing; whether only my copy burns comes from the timers, so a message that left the list cannot become "delete for everyone".
- **Updater:** the newest signed date is remembered also when nothing is offered, so a withdrawn release is not offered again; unknown download kinds are skipped, a bad known one still refuses the manifest; signature before parsing, as before.
- **Drafts left by 0.5.0:** kept off the server until added to or released by hand.
- **404s:** only Mattermost's own counts as "there is none".
- **Release scripts:** the FFmpeg formulae are now fetched at the commit whose checksum brew gave, and checked. The test server listens on 127.0.0.1 only and makes random passwords in an owner-only folder.

No `unsafe` was added in `src/` (still forbidden); I saw none added elsewhere in the diff.

## What was read

- **In full (without tests unless noted):** `src/offline_key.rs`, `src/offline_dir.rs`, spec 079; `src/offline.rs` and `src/offline_ui.rs` (with the tests shown in the first half of each test module); of audit 10's unread list `packaging/windows/test-install.ps1`, `tools/check-helpers.sh`, `tools/testserver/*`.
- **As changes only:** `src/files.rs`, the drain, main, worker, api, store, settings, servers, serverprefs, tray, launcher, latex, draftsync, drafts and updater modules, `update-core`, `deny.toml`, the changed `tools/` scripts.
- **In part:** `src/files/browser.rs` (first 1,000 lines of the file and its change to `files.rs`; most of its tests not read), `tools/ffmpeg-notices.sh` (first 200 lines), `src/helper.rs` and `video-helper/src/session.rs` (the parts audit 10 left, by range).

## Not checked

- **Not run:** the app, any real server or keychain, anything on Windows or Linux (D-Bus, their folder checks and sandboxes were only read), no fuzzing, no throw-away test.
- **Not read:** most other test code (`src/testserver`, `src/admin/testserver`, `src/demo.rs`, `src/perfbench.rs`), `THIRD-PARTY-NOTICES.md`, `THIRD-PARTY-FFMPEG.md`, `assets/`, the other specs (078 among them), dependency sources (aws-lc-rs, keyring, zbus, FFmpeg, WebKitGTK, hayro, RaTeX, `image`).
