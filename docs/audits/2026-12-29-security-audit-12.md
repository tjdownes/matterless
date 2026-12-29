# Security audit 12, 2026-12-29

Read-only audit of `next` at `ea361348`. Scope: everything merged since audit 11 (`git diff 134387ff..HEAD`): the Files window's picture cache, video, server search and burn-on-read lock; the offline follow-ups; the tray's Settings item and the Linux tray remake; update key rotation; test server changes; the refactor. Model: `claude-sonnet-5-6`.

Threat model: as in audits 10 and 11 (server and everything it sends, integrations, preferences, update manifest, other local users and programs, a TLS-inspecting gateway, files of the offline copy).

**0 P1, 0 P2, 2 P3, 4 Info.** I found no way for the new code to run code, write outside the chosen folder, save a burn-on-read file through the Files window while the server offers the feature, or put a burn-on-read message onto the disk.

Tools:
- `tools/audit.sh`: passed (exit 0). cargo audit: 691 dependencies against 1,698 advisories; cargo deny: advisories, bans, licenses, sources ok. One new warning from cargo deny (P3 1).
- `tools/check-secrets.sh --all`: passed (exit 0).
- `cargo test --workspace` (macOS, no keychain): passed (1,932 passed, 0 failed, 191 ignored).

## P3

### 1. A fixed `zbus` 5.x exists now, and the advisory is still ignored
- **Where:** `Cargo.lock:7067-7068` (`zbus 5.19.0`), `deny.toml:13`, `tools/audit.sh:12`.
- **Scenario:** Linux only. RUSTSEC-2026-0724 was accepted because 5.x had no fix (audit 11, Info 2): another program of the same user can cut the tray, saved sign-in and screen-reader connections. cargo deny now reports "upgrade to ^5.19.1", and `cargo update -p zbus@5.19.0 --dry-run` moves `zbus` and `zbus_macros` to 5.19.1. A release built from this lock file ships a flaw that has a fix, and the reason written beside the ignore is no longer true.
- **Fix:** `cargo update -p zbus@5.19.0`; remove the ignore from `deny.toml` and `tools/audit.sh`; extend the ban to `zbus:>=5.0.0, <5.19.1`; correct the text in `docs/decisions.md`; close `mtl-2n2h`. Then look again at `mtl-6hcn`.

### 2. In the key rotation release nothing checks the new public key
- **Where:** `tools/make-manifest.sh:25`, `docs/releasing.md:190-197`.
- **Scenario:** `src/update_key.rs` normally cannot be wrong unnoticed: the manifest is verified against it. With `UPDATE_VERIFY_KEY` set it is checked against the old key instead. A wrong paste (the key of another folder, or an altered character that still decodes) ships, and every copy that takes that release can never verify a later manifest. The private key file has the same form as the public one, so pasting it would also publish it.
- **Fix:** add a step before the release to `docs/releasing.md`: sign any manifest with the new private key and run `update-tool verify <it> --pub <the value in src/update_key.rs>`. It needs no CI secret.

## Info

1. **What the burn-on-read lock of the Files window rests on** (`src/files.rs:986-1031`). It applies only while the server offers burn on read; if an administrator switches the feature off while such messages still live, a server with a search engine would list their files unlocked (as before this change). It relies on `POST /posts/ids` returning a burn-on-read message with its type, or not at all; this was not tried against a server and there is no server test for that route. Every other case fails closed.
2. **More than 200 unchecked messages at once** can only happen when burn on read is switched on while the window already lists many files (`check_listed_posts`). The rest stay on "checking…" until another page or search arrives, with no **Check again**. Fails closed; no bead proposed.
3. **`verify_key` is a plain workflow input** and appears in the run's log. The description warns against pasting a `.key` file. It reaches the script through the environment, not the command text, so it cannot inject a command.
4. **Carried, not re-checked:** `mtl-rp1r`, `mtl-2a45` (signing secrets and who may use them), `mtl-ooj9` (private security reports), `mtl-2aon` (no Windows sandbox for the formula and PDF helpers), `mtl-1yky` (no owner check of the offline folder on Windows). I did not query GitHub. The unused ignores in `deny.toml` (RUSTSEC-2026-0192, -0370, -0371, -0372) still match nothing for cargo deny.

## What held up

- **Files window pictures:** only the signed-in server's `/files/{id}/preview` and `/thumbnail` with ids checked by `safe_id`; size, side and memory limits on decoding; at most 4 on their way and 80 kept; a locked, burn-on-read or gone file is not asked for; a burned file's tiles are dropped and a late answer ignored; a sign-out or switch starts a fresh app.
- **Video there:** offered only for a type the server calls video, under the size setting and where the helper runs; never for a locked or burn-on-read file; no poster is downloaded by the window.
- **Server search:** `:`, `"`, `*` and leading `-` are removed, so no operator can be typed; the channel filter stays and foreign rows are dropped; 10 words, one request at a time after a pause; rows go through the same parser, caps and lock as a page. `docs/help.md` says the text goes to the server.
- **Lock:** `is_burn_file` includes locked files, so Save, Open, Save all, the viewer and the public link refuse them; an answer for an old window is dropped; an error or a left-out message keeps the lock; the answer's message text is not kept.
- **Offline, other servers:** a removal event only ever deletes; it is matched to the server's address and the account of the copy; without the key the whole copy of that server goes. Deletions still run in order under one lock, also on the new thread at a switch of servers, and quit waits for them.
- **Webhook marker:** a flag, not the webhook's chosen name; older copies still read.
- **Lock file:** the lock is taken before the second-name check, so a planted hard link cannot make a held copy look abandoned.
- **Tray:** the Settings item does nothing when signed out or under a dialog; the Linux remake is one try per click of the close button.
- **Refactor and test code:** in the refactored files, the added lines that match no removed line were looked through: besides the features above they are small performance and fix changes (channel list lookups, status pictures of rows out of view, the channel details reload wait, link and card pictures the server calls GIF or another format the decoder refuses are no longer fetched), none of security concern. The new test stand-ins listen on 127.0.0.1; the demo stays behind its feature.

No `unsafe` was added.

## What was read

- **As changes:** `.github/workflows/manifest.yml`, `tools/`, `update-core`, `update-tool`, `src/files.rs`, `src/files/browser.rs`, the offline modules, `src/servers_live.rs`, `src/tray.rs`, the worker, api, drain, pics, media, preview and proto modules, and the docs and specs 078 and 079.
- **Moved code:** by the line comparison only, not read again in place.
- **Files earlier audits did not read:** of `tools/ffmpeg-notices.sh` the rest (from line 200); of the test code, `demo.rs` and `perfbench.rs` only searches for network, process and file calls and the changed lines.

## Not checked

- **Not run:** the app, any server or keychain, the workflow, anything on Windows or Linux; no fuzzing.
- **Not read:** most test code, `THIRD-PARTY-NOTICES.md`, `THIRD-PARTY-FFMPEG.md`, `assets/`, specs other than 078 and 079, dependency sources (among them what `zbus` 5.19.1 changes).
