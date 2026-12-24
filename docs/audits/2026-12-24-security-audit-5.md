# Security audit 5, 2026-12-24

Read-only audit of `next` at `548ef2d`, covering code merged since security audit 4 (`7c6ab3b`): admin writes and the config editor, profile security, the in-app updater, bot buttons and dialogs, downloads, draft sync and bookmarks. Model: `claude-sonnet-5-6`.

**0 Critical, 0 High, 0 Medium, 3 Low, 6 Info.** All findings come from reading code. No tests were run and nothing was reproduced.

`tools/audit.sh` passed: cargo audit (1691 advisories, 653 dependencies) reported no failures, and cargo deny reported advisories, bans, licenses and sources ok. It warned `advisory-not-detected` for four ignore entries (`deny.toml:10-13`: RUSTSEC-2026-0192, -0371, -0370, -0372).

## Low

### 1. Text typed before "Burn on read" is switched on is already on the server as a plain draft
- **Where:** `src/draftsync.rs:340-387` (saved after `DEBOUNCE` = 2 s; the burn check at line 349 only applies once the switch is on).
- **Failure:** type a secret, pause for two seconds, then switch Burn on read on. The text has been stored as an ordinary draft on the server and pushed to your other devices. It is deleted when the switch goes on, but if that request fails it stays until a retry succeeds (every 30 s while the app runs).
- **Note:** `docs/help.md:318` says burn-on-read text is never sent, then that switching it on removes the earlier server copy. The first half reads stronger than the behaviour.
- **Fix:** reword the help to say that switch it on before typing a secret. Holding back sync for every channel where burn-on-read is offered would be the stricter choice (owner decision).

### 2. Merged drafts can repeat text and have no size cap
- **Where:** `src/draftsync.rs:120-128` (`merge`), used at line 229.
- **Failure:** both texts are kept whenever neither contains the other. With `a` here and `b` elsewhere the box becomes `a\nb`. If the other device adds one character before this one has saved, the next update gives `a\nb\nbX`. Each further collision repeats the other device's text again. `MAX_BYTES` is applied to incoming drafts (line 80) but not to the merged result.
- **Limit:** needs two devices typing in the same box within about two seconds of each other. No text is lost.
- **Fix:** when `theirs` extends the last copy seen from the server, replace that copy inside the box instead of appending; skip the merge (keep mine, say so) if the result would exceed `MAX_BYTES`.

### 3. A 500 or 503 on an admin create is reported as a refusal
- **Where:** `src/admin/hooks.rs:333-335` (`no_answer`: only transport errors, 502 and 504), used by `src/admin/hooks.rs:341` and `src/admin/accounts.rs:113`. `src/api.rs:542-544` (`may_have_happened`) includes 500 and 503.
- **Failure:** the server creates a token, webhook or user and then answers 500 or 503. The app says it failed. For a personal access token this can leave a live token whose value nobody saw; a retry makes a second one.
- **Fix:** use `api::may_have_happened` in both places and delete `no_answer`.

## Info

4. **One click on a file bookmark downloads and opens it** (`src/bookmarks.rs:299-301`). The button shows a name chosen by whoever added the bookmark; the file name is only in the hover text. It is limited to the openable types (`src/files.rs:27`), macro formats excluded, and quarantine is required. Documented in the help. A member who can add bookmarks could still hand a crafted PDF or Office file to the system viewer on one click.
5. **Config secret masking depends on the key name** (`src/admin/config.rs:80-84`). `ImageProxySettings.RemoteImageProxyOptions`, which can hold the proxy's HMAC key, matches none of the words. It is safe only if the server masks it (not verified). Also, values in the confirmation are cut at 450 characters (`config.rs:26`, `config.rs:274`), so the tail of a long list change is not shown before APPLY.
6. **Copied tokens and secrets stay on the clipboard** (`src/security.rs:458`, `src/admin/accounts_ui.rs:338`, `src/admin/hooks_ui.rs:368`). Only on an explicit Copy.
7. **The updater keeps the previous version on disk** as `.<name>.previous` (`src/update_install.rs:325-327`), so a vulnerable build remains beside the new one until the next update. Deliberate, for rollback by hand.
8. **The draft hash in the settings file is unsalted and fast** (`src/draftsync.rs`, `server_copies`). Someone who can read the owner-only file could guess a short draft from it. When drafts are not being saved, only hashes for deletions still to be confirmed are written.
9. **Stale comment in the release workflow** (`.github/workflows/release.yml`, above `publish`): it says the signed manifest is not produced by CI, but `.github/workflows/manifest.yml` now does that by hand dispatch.

## Looked at, nothing to report
- **Updater:** manifest signature, URL and redirect allow-lists, size and SHA-256 rechecks, macOS code-signing requirement pinned to the same team and identifier, symlink checks, private temporary folder, swap and rollback. Linux AppImage authenticity rests on the manifest key alone.
- **Dialogs and buttons:** a form opens only for a click or command made here, fields are capped, password undo history is cleared, web links ask first, buttons are off on burn-on-read posts.
- **Images in messages:** `markdown::prepare` turns them into links as its last step, so a message cannot name an `ml-emoji://` texture (for example the MFA QR code).
- **Profile security and admin:** secrets are zeroed or cleared from undo history, writes are sent once, ids are checked before they go into paths, stale-user checks and typed confirmations hold.
- **Downloads:** file names cleaned, no executable bit, quarantine as before; log and report downloads are owner-only.
- **Sign-out:** admin, security, dialog, bookmark, draft-sync and custom-emoji state is reset.

## Earlier findings
- Security audit 4, findings 1 to 4: fixed.
- Audit 4 finding 5 (quadratic scan, `src/social.rs:78`): still open. `.filter(|&e| e <= 10)` does not limit the `find` before it.
- Audit 4 findings 6 and 7: accepted or recorded, unchanged.
- `mtl-6w3h` (verify signed hash and size before install): the code now does this; the bead can be closed.
- `mtl-f5ec` (manifest in the publish job): `manifest.yml` covers it as a manual step; the owner should decide whether that closes it.
- `mtl-6s1f` (manifest replay or freeze) and `mtl-2a45` (signing secret protection): still open. Downgrades are refused.

## Not checked
- No behaviour was tried against a real server, and endpoints were not compared with the Mattermost server source. This includes draft echo suppression by connection id and whether the server keeps a draft's `burn_on_read` type.
- No Windows or Linux runtime behaviour.
- Read only in part or by search: `src/admin/{users,teams,channels,schemes,stats,list,hooks_ui,kit}.rs`, `src/{threads,navkeys,details,custom_status,teams,categories}.rs`.
- The video sandbox (`mtl-oh3`) and the vendored patch beyond its stated change.
