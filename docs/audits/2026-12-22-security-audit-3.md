# Security audit, 2026-12-22

Read-only audit of `next` at `55476ff`. Finding 1 is fixed (PR 49, beads mtl-ioiz and mtl-rf9y; not yet released). Finding 2: the module comment now states the limit. Open: mtl-uaka (3), mtl-nfu1 (4), mtl-wsqc (5).

**Security audit of `origin/next` at `55476ff`: 0 Critical, 0 High, 1 Medium, 2 Low, 2 Info.** I found these by reading code. I ran no tests and did not reproduce any of them.

**Medium**

1. **Burn-on-read text can end up on disk and later go out as a normal message** (`src/drafts.rs:128-155`, `src/priority.rs:155-160`, `src/ui_compose.rs:123-126`).
   - `sync_drafts` excludes burn text only for failed sends. Text still in the box with the burn chip on is saved like any other draft.
   - The chip is also cleared when you switch channel, but the text stays.
   - Scenario: type a password, turn on burn-on-read, check another channel, come back and press Enter. It is sent as a permanent message with no warning. Quitting and reopening does the same, and the password is in the settings file in the meantime.
   - `docs/help.md` says "A burn-on-read message is never written to disk".
   - This predates 2026-12-21, but I found no mention of it in the earlier audits.
   - Fix: keep the burn setting with each channel's draft, and never save a draft that has it on. Alternatively, clear the text along with the chip.

**Low**

2. **Retry can post a message twice** (`src/outbox.rs:4-5`, `src/outbox.rs:119`).
   - A send times out after 30 s but the server has already stored it, and the live connection misses the echo.
   - After reconnecting, the message is in the list and the "Not sent" row is still there, because fetched posts carry no `pending_post_id`. Retry then posts it again.
   - `docs/help.md` already documents this limit. The module comment still says the server will not post it twice, so fix the comment at least.

3. **"Add to channel" on a profile card acts on one click** (`src/profile.rs:361`, `:400`).
   - A mis-click in the list adds the person to a private channel, with its history, with no confirmation.
   - Two channels with the same display name look identical there.

**Info**

4. **A missing burn or priority warning.** If the live echo arrives first and the HTTP request then fails, `on_send_failed` (`src/drain_session.rs:66`) returns without checking that burn-on-read or priority was applied. This needs both a server that drops the setting and a failed request.

5. **New unmaintained dependency:** `chrono-tz` 0.10.4 (RUSTSEC-2026-0555). `cargo audit` shows 0 vulnerabilities and 6 unmaintained warnings. `cargo deny` passes advisories, bans and sources.

**Looked at, nothing to report:** admin pages, system notices, hashtag and mention links, bot name and picture overrides, edit history, typing events, invite join and the single-instance socket.

**Not checked**
- Licences (`cargo deny` licence check) and the video sandbox.
- The open beads, so a finding may already be filed.
- Whether a real server behaves as the code assumes, and the Windows and Linux runtime behaviour.
- Only skimmed or searched: `categories.rs`, `channels.rs`, `settings.rs` (themes), `embeds.rs`, `main.rs` outside the send, edit, drop and sign-out paths, `ui_frame.rs` keyboard handling, `picker.rs`, `emoji.rs`, and the markdown popups apart from the shared link handling.
- Not read: `update*` (covered by the 0.5.0 release audit), packaging scripts, `update-tool`.
