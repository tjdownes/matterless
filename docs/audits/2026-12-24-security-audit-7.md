# Security audit 7, 2026-12-24

Read-only audit of `next` at `23a50eb`, covering code merged since security audit 6 (`4030ed7`): client bug fixes, accessibility names, spell check, multiple servers, tray icon and start at login, sync fixes, admin environment actions, the permission scheme editor and the local test-server harness. The standing risks were checked again. Model: `claude-opus-5-6`.

**0 Critical, 0 High, 1 Medium, 3 Low, 4 Info.** No way was found to send one server's token to another server's host. Findings 1 and 2 were reproduced with throwaway unit tests and finding 4 with a local listener; the others come from reading code. The tests are not committed.

`tools/audit.sh` passed (exit 0): cargo audit (1691 advisories, 664 dependencies) reported no failures, cargo deny reported advisories, bans, licenses and sources ok, and the third-party notices are up to date. As in audits 5 and 6 it warned `advisory-not-detected` for four ignore entries (`deny.toml:10-13`).

## Medium

### 1. After a server switch, a window hidden to the tray cannot be brought back from it, and the tray's Quit only hides
- **Where:** `src/servers.rs`, `switch_server`: the new `App` gets a fresh `tray::State`. `main` (second launch, Dock click, quit hold) and `tray::listen` (set once) keep the first `Signals`.
- **Failure:** with "close to tray" on, switch server, then close the window. Tray **Open**, a Dock click or a second launch set a flag nobody reads. **Quit** in the tray menu is taken for the close button and hides the window. The app goes on running, signed in; a `mattermost://` link or a notification click still shows it.
- **Test:** set `app.tray.signals`, switch, call `show` on it, run `tray_tick`: still hidden.
- **Severity:** no attacker needed and nothing leaks; Medium because the user cannot quit or reach a signed-in app the normal way.
- **Fix:** carry the tray state over in `switch_server`, and test it. Bead `mtl-gchi` (also found by Ponytail audit 7).

## Low

### 2. A slow old server can switch the new server's session to direct picture loads
- **Where:** `src/worker.rs:331` sets the process-wide `NO_PROXY` (`src/embeds.rs:435`) after the last `stale` check. Since servers can be switched, two workers can be alive at once.
- **Attack:** server A shows its teams, then holds back `/config/client`. The user signs out and switches to B within the request timeout (30 s). A then answers `HasImageProxy: false`. Until the next sign-in, link previews on B load straight from their sites, which see the user's address although B has an image proxy (with "ask before direct pictures" off, the default).
- **Test:** two workers and two fake servers on 127.0.0.1; B's flag flips when A answers.
- **Fix:** keep the flag per session (for example in `Caps`). `REASONS` in the same file is shared the same way. Bead `mtl-krqj`.

### 3. Removing a server can leave a live session or a saved token without saying so
- **Where:** `src/servers.rs`, `remove_server`.
- **Failure:** the logout error is dropped, although `docs/help.md` says the session is ended. The list entry goes before `token_clear`, so when the keychain refuses, the error is shown once and the token stays with no entry to retry from. If the token cannot be read, the logout is skipped silently. Someone who removes a server because the computer is shared or the token leaked believes it is dead.
- **Also:** a token that could not be saved at sign-in is only abandoned on a switch, so its session stays open. A switch from a server not kept signed in loses the "sign-out failed" message (`mtl-p8lj`, Ponytail audit 7).
- **Fix:** delete the token first, keep the entry if that fails, and report a failed logout as **Sign out** does. Bead `mtl-qhjn`.

### 4. The test-server script can send its passwords to a web proxy, and the secret scan does not know its password file
- **Where:** `tools/testserver/server.sh`, `seed` (`curl` without `--noproxy`); `tools/check-secrets.sh`, `NAMES`.
- **Failure:** with `http_proxy` set and no `no_proxy`, `curl` sends alice's password, and then her token, to the proxy (checked with a fake password and a local listener). A copy of `seed.json` staged in the repo passes `check-secrets.sh` (checked: exit 0).
- **Limit:** only random passwords of a throwaway server bound to 127.0.0.1. The file lives outside every checkout. The Rust tests are not affected: the client never uses a proxy for plain http.
- **Fix:** `curl --noproxy '*'`; add `seed.json` to `NAMES`. Bead `mtl-o29h`.

## Info

5. **Spell check keeps typed text in memory** (`src/spell.rs`, thread-local `STATE`): the last layout of each box, with its full text (burn-on-read included), and the checked words outlive sign-out and a server switch, where egui's undo history is cleared for that reason. Never written to disk. Bead `mtl-n0x3`.
6. **Role grants that need no typed word** (`src/admin/schemes_edit.rs`, `ROLE_GRANTS`): giving every member `edit_others_posts` or `manage_others_bots` is listed in the question but takes one click, while five role-management grants need GRANT. The list could be longer. No bead.
7. **Test images are pinned by tag, not digest** (`tools/testserver/compose.yaml`). Developer machine only. No bead.
8. **Carried over:** the comment at `.github/workflows/release.yml:109` still says CI does not produce the signed manifest.

## Looked at, nothing to report
- **Tokens per server:** the keychain or session file is keyed by the normalized address. `Resume` uses the address the token was read for, and the form cannot be edited while it is read. Each `Client` holds one base address and one token and follows no redirects. The unread check builds one client per server and tags its answers with that address; answers for unlisted servers are dropped. The recent-emoji save now carries its own client.
- **Switching:** a new `App`, worker and channels. Late events and notification clicks of the old one reach nobody, a waiting message link and a browser sign-in are dropped, and the sign-in window closes. Drafts and searches are applied only for the same server and user id. Other statics are flags, counters or the X card cache (public data).
- **Config:** a damaged `others` costs only the list; the backup copy has no drafts or searches of any server; files stay owner-only.
- **Spell check:** local system checkers only; the language name is filtered before it becomes a file name; dictionary size, words per frame, marks and cache are bounded; the `unsafe` in `spell-win` frees each string once.
- **Start at login:** per user; control characters are refused; paths are escaped for plist and desktop entry and quoted for the registry; `reg.exe` runs from the system folder. Disk images and translocated copies are refused.
- **Tray and quit hold:** the added `unsafe` in `url-handler` matches AppKit's signatures, and logout or shutdown is never held.
- **Environment actions:** each confirmed and sent once; typed secrets and logins in addresses are not shown; masks go back only as the server gave them; the salt is 160 random bits.
- **Scheme editor:** the system administrator role and console permissions are never written; ids are checked; a role that cannot be read whole is not written; stale data stops the save; guests get only the web console's list. For bot tokens the server itself refuses system administrator targets (read in its source).
- **Sync, emoji and names:** live emoji, favorites and picture retries are capped; own-name fields that now keep script joiners are cleaned where shown.
- **Integration tests:** `http` on `localhost` or `127.0.0.1` only, tested against look-alike addresses, and ignored by default.
- **Standing risks, read again:** update signature, version and address rules, download checksum and re-check before install, `signin-helper` navigation and SSO answer rules, address rules (`normalize`, no redirects, public addresses only for direct loads), file name cleaning.

## Earlier findings
- Audit 6 Low 1 (`mtl-rid0`) and Low 2 (`mtl-9kcc`): fixed. Info 3 (`mtl-82u0`): still open.
- `mtl-6s1f` (manifest replay or freeze) and `mtl-2a45` (signing secret protection): still open.

## Not checked
- Nothing was run against a real or test Mattermost server; the harness was read, not started. The app was not run.
- Windows and Linux behaviour (tray, start at login, spell check) was only read. The new dependencies (`tray-icon`, `ksni`, `spellbook`) were not read in source.
- The real keychain was not touched, so finding 3 was not reproduced.
- Markdown and link filtering, the image decoders and the video helper did not change in this range and were not read again in full; the video sandbox stays `mtl-oh3`.
- The accessibility changes, `config_fields.rs` and `THIRD-PARTY-NOTICES.md` were read only in part.
