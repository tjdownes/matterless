# Security audit 13, 2026-12-31

Read-only audit before release 0.6.2, at `9323f2df` (`release/0.6.2`). Scope: everything since audit 12 (`ea361348..HEAD`), above all `v0.6.1..HEAD`: the viewer's zoom and sharp copy, the Tether dialogs and one control style, the About update button, plain-text previews of markdown, statuses on a server with them off, reading only in an active window, the Windows focus change, the D-Bus updates. Model: `claude-sonnet-5-6`.

Threat model: as in audits 10 to 12 (server and everything it sends, other users and integrations, preferences, update manifest, other local users and programs, a TLS-inspecting gateway, files of the offline copy).

**0 P1, 0 P2, 1 P3, 4 Info.** I found no way for the new code to run code, write a file, save or keep a burn-on-read file, or act on a thing other than the one a dialog names.

Tools:
- `tools/audit.sh`: passed (exit 0). cargo audit: 692 dependencies against 1,712 advisories; cargo deny: advisories, bans, licenses, sources ok. The four ignores that match nothing for cargo deny are still there.
- `tools/check-secrets.sh --all`: passed (exit 0).
- `cargo test --workspace` (macOS, no keychain): passed (1,969 passed, 0 failed, 191 ignored).

Audit 12's two P3 findings are fixed: `zbus` is at 5.19.2 and 6.10.0 with the RUSTSEC-2026-0724 ignore gone, and `docs/releasing.md` now checks the new key pair before a key rotation release.

## P3

### 1. A tied destructive dialog can move while it is open
- **Where:** `src/dialog.rs:551-558` (the card is placed again every pass, and the remembered spot is dropped when the line no longer reaches), `src/tether.rs:137-157`.
- **Scenario:** "Delete this message?" is open on a message near the bottom of a busy channel. Other people's messages push the target up; once the line no longer reaches, the card moves to another side of the target, or to the middle when the target leaves the view. Anyone who can post in the channel causes this. A click on its way to **Cancel** then lands elsewhere: most often outside the card (which only closes it), but the new spot can overlap the old one, with **Delete** where the pointer is. Before this release the card never moved.
- **Confirmed:** by reading the placement code; a misclick was not reproduced, and the attacker cannot see the pointer.
- **Fix:** for a dialog with `destroys`, keep the card where it was first placed and only drop the ring and line when they no longer reach.

## Info

1. **Zooming decodes the uploader's own bytes** (`src/mediathreads.rs:105-126`, `src/media.rs:40-43`). Until now the viewer showed only the server's preview. The original is fetched only on zoom, up to 8 MiB, not for burn-on-read files, decoded in the app process with the same format list, side and memory limits and panic guard as link pictures, one large decode at a time; it is not written to disk. A flaw in the PNG, JPEG or WebP decoder is now reachable by any channel member through a file, not only through link pictures.
2. **A new Linux dependency,** `zocket` 0.3.0, came with `zbus` 6.10.0 and uses `unsafe` for socket calls. Its source was not reviewed (line and `unsafe` counts only).
3. **The Windows focus change** (`src/main.rs:1250-1255`) lets the window's own answer mark the input as focused, and marking channels read now depends on that. A wrong "focused" from the system would mark messages read while the user is away. Not tried on Windows.
4. **Carried, not re-checked:** `mtl-rp1r`, `mtl-2a45` (signing secrets and who may use them), `mtl-ooj9` (private security reports), `mtl-2aon` (no Windows sandbox for the formula and PDF helpers), `mtl-zn3a` (licence review). No open P1 `audit` bead. I did not query GitHub.

## What held up

- **Sharp copy:** the request is cancelled and the textures dropped when the viewer closes, turns to another file or channel, opens the player, or the message burns or is deleted (also with the window hidden); a late answer for another file is ignored; a cancelled job is not fetched. The connection of its own is built like the others (no redirects, system certificate roots, same proxy rule).
- **Viewer:** a burn-on-read file has no Save, Save as or public link, and its text cannot be selected. The **Open** button is gone from the viewer.
- **Tether:** the lit target is only painted; egui's clear backdrop stays, so it cannot be clicked. The target is named by id, a target under another window is not lit, and the action still uses the id the dialog holds. Destructive questions focus nothing, and text is no longer typed into a box under another dialog.
- **Admin question:** server, object and effect are still cleaned and capped; the object is now only in the title, which wraps and is not cut.
- **Markdown as plain text** (forward preview, the intro of an integration's dialog): drawn as a plain label, and link destinations are now shown beside their words, which is better than hiding them.
- **Statuses:** only a list or `null` counts as an answer; an empty status removes my own old Do Not Disturb, so held notifications are released. It trusts the server, as statuses always did.
- **Active window:** nothing is marked read while the window is inactive; files of burn-on-read lists are asked in chunks of 200, each message once.
- **About:** its Install, Download and Restart buttons go through the same function as the banner's, so the same signature and hash checks.
- **Test server:** `server.sh test` now wipes, which touches only this project's test data.

No `unsafe` was added to this repository's code.

## What was read

- **As changes:** `Cargo.toml`, `Cargo.lock` (versions), `deny.toml`, `tools/`, and in `src/` the changes to `preview`, `media`, `mediathreads`, `tether`, `dialog`, `admin/`, `api`, `drain*`, `files`, `unread`, `threads`, `navigate`, `tray`, `ui_*`, `main`, `draftsync`, `notifprefs`, `markdown`, `forward`, `forms*`, `details`, `history`, `servers`, `security`, `settings`, `update_ui`, `about`, `offline_ui`, `channels`, `categories`, `teams`, `teamdlg`, `pdf`, `pdf_view`, `player`, `kit` (without its unchanged context), `a11y`, `rowcache`, `pins`, `scheduled`, `priority`, `proto`, `worker`, `post_view`, `search`, `dm`, `emoji_admin`, `custom_status`, `icons` (in part).

## Not checked

- **Not run:** the app, the server tests, any server or keychain, a workflow, anything on Windows or Linux; no fuzzing of the decoders.
- **Not read:** most test code (including `src/testserver*` and the moved `src/files/browser/tests.rs`), `THIRD-PARTY-NOTICES.md`, `THIRD-PARTY-FFMPEG.md`, `assets/`, the design pages and specs, the changes inside the updated dependencies (`zbus`, `zvariant`, `zocket` and others in `Cargo.lock`), and files nobody changed since audit 12.
