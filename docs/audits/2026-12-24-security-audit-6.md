# Security audit 6, 2026-12-24

Read-only audit of `next` at `4030ed7`, covering code merged since security audit 5 (`548ef2d`): single sign-on and the Linux sign-in window, the full-screen Admin console, rendering (click-to-load Markdown images, mention highlights, code colours), draft sync, followed-thread summaries and the live collapsed-threads switch, and the Linux packaging changes. Model: `claude-sonnet-5-6`.

**0 Critical, 0 High, 0 Medium, 2 Low, 4 Info.** All findings come from reading code. No unit tests were run and nothing was reproduced.

`tools/audit.sh` passed (exit 0): cargo audit (1691 advisories, 654 dependencies) reported no failures, and cargo deny reported advisories, bans, licenses and sources ok. As in audit 5 it warned `advisory-not-detected` for four ignore entries (`deny.toml:10-13`).

## Low

### 1. Burn on read does not remove the server draft of a held-back box
- **Where:** `src/draftsync.rs`: `over_total` and the too-long branch of `take_remote` put the key in `dsync.foreign`; `draft_sync_tick` counts a foreign key as `held` even when burn-on-read is on.
- **Failure:** text typed here is uploaded; another device types further; the newer copy cannot be taken (more than 4 MiB of drafts, or both texts too long for one box). Switching Burn on read on then sends no delete, so a copy containing the typed text stays on the server. `docs/help.md:335` says switching it on removes that copy.
- **Limit:** needs very large drafts, so it is unlikely.
- **Fix:** keep keys held back for size apart from burn drafts written elsewhere, and let burn-on-read delete the former. Bead `mtl-rid0`.

### 2. A long host name in the picture consent line loses its end
- **Where:** `src/embeds.rs`, `ask` and the "Load directly from" button in `failure_ui` (`clean_to(host, 60)`). Messages can now offer pictures (`markdown::image_urls`), so the author picks the host.
- **Failure:** `images.yourcompany.com.<long label>.evil.example` is shown as its first 60 characters and an ellipsis. On a server without an image proxy the click tells `evil.example` the reader's address while the line appears to name the company.
- **Fix:** cut the start and keep the end, as `signin-helper`'s `title` does. Bead `mtl-9kcc`.

## Info

3. **A typed temporary password survives an Admin console page change** (`src/admin/screen.rs`, `drafts_behind_page`; the user stays open, so `user_actions.forget` is not called). It stays masked and is dropped when the console closes. The function's comment says typed secrets do not survive. Bead `mtl-82u0`.
4. **Single sign-on by browser has the limits of the server's design** (`src/sso.rs` header): the one-time code is not bound to the attempt, and `client_token` is visible in the browser, so another `mattermost://` handler or a login CSRF is possible. Documented in the README and help. Accepted, no bead. Linux avoids both by using its own window.
5. **The sign-in window relies on the distribution's WebKitGTK** for its security updates. It loads any `https` page the sign-in leads to. The AppImage bundles none of it.
6. **Carried over:** the comment in `.github/workflows/release.yml:109` still says CI does not produce the signed manifest (audit 5, Info 9).

## Looked at, nothing to report
- **SSO:** 256-bit per-attempt value; the answer must match scheme rewrite, host, port, path and value, with one plain code, in time (monotonic and wall clock), once. Answers are never queued as message links or logged. Every other sign-in or Cancel ends the attempt. Server button labels are cleaned and cut.
- **Sign-in window:** the start page goes over stdin, the answer over stdout with a bounded read; it keeps nothing on disk; new windows, downloads, permissions and full screen are refused; other schemes and foreign `http` are refused; the title names the committed page's host. No fallback to the system browser on Linux, and outside links are ignored there.
- **Pictures in messages:** nothing is fetched before a click (except as link previews already allow), at most 5, none for burn-on-read; web addresses only; direct loads keep the public-address and no-redirect rules.
- **Mentions and code blocks:** a hand-written `ml-me:` link is highlighted only when it reads as the mention it names; the fence language is filtered and cut; the new highlighter is one linear pass.
- **Admin screen:** it counts as a modal for shortcuts, drops and pastes; permission loss, sign-out and session end drop its state; secrets typed in settings are dropped on page change; an unseen token survives closing; nothing under it is marked read; restart for an update asks first.
- **Draft sync:** at most 4 writes plus open boxes and burn deletes; every change to a hidden box goes through `DraftMap`; merged and total sizes are capped.
- **Login form and kit fields:** password boxes now clear egui's undo history.
- **CI and packaging:** the new Linux job steps use no secrets; the helper's libraries are in the `.deb` dependencies.

## Earlier findings
- Audit 5 Low 1: help reworded; holding sync back remains an owner decision (`mtl-c0gk`).
- Audit 5 Low 2: size cap and the appended-copy case fixed; the rest is `mtl-zxa7`.
- Audit 5 Low 3: fixed (`may_have_happened`). `mtl-p223` is still open and can be closed.
- Audit 5 Info 4 to 8: unchanged.
- Audit 4 finding 5 (quadratic scan, `src/social.rs`): still open. Findings 6 and 7: unchanged.
- `mtl-6s1f` (manifest replay or freeze) and `mtl-2a45` (signing secret protection): still open.

## Not checked
- No behaviour was tried against a real server, identity provider or Mattermost server source.
- The sign-in window was not built or run (Linux only), and `wry`/WebKitGTK behaviour was not read in their sources. No Windows runtime behaviour.
- Read only as diffs or in part: `src/admin/*` (beyond `screen.rs`), `src/{threads,channels,kit,teamdlg,notifprefs}.rs`, `tools/third-party-notices.sh`; the regenerated `THIRD-PARTY-NOTICES.md` was not read.
- The video sandbox (`mtl-oh3`) and unchanged files earlier audits did not read.
