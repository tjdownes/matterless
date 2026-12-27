# Security audit, 2026-12-24

Read-only audit of `next` at `7c6ab3b`, covering code merged since the 2026-12-22 audit (`55476ff`). Model: `claude-sonnet-5-6`.

**0 Critical, 0 High, 0 Medium, 2 Low, 5 Info.** All findings come from reading code. No tests were run and nothing was reproduced.

`tools/audit.sh`: cargo-deny reported advisories, bans, licenses and sources ok, with four "advisory was not encountered" warnings (likely stale ignore entries). I did not review cargo-audit's warning list.

## Low

### 1. "Send now" and scheduling do not check that burn-on-read or priority was applied
- **Where:** `src/api.rs:1020` (`schedule`), `src/api.rs:1033` (`post_raw`), `src/scheduled.rs:108-121` (`now_body`), `src/scheduled.rs:190-192`.
- **Attack or failure:** both calls throw away the server's reply. A normal send checks it (`priority::unapplied`) and warns when the server ignored burn-on-read. These paths do not, so a secret could be posted permanently with no warning.
- **"Send now" also depends on the listing:** it adds the burn type only if the stored scheduled message still carries `type`. I could not verify that a real server keeps that field.
- **Fix:** return the post from `post_raw` and run `unapplied` on it. After `schedule`, check that the returned object kept `type` and `priority`, and warn if not. Verify once against a real server.

### 2. Cards on an opened burn-on-read post load pictures from other sites
- **Where:** `src/cards.rs:163-164`, called from `src/post_view.rs:589`.
- **Attack:** the sender of a burn-on-read message adds `props.attachments[].image_url` pointing at their own host. On a server without an image proxy, with direct loading on (the default), opening the message tells that host the reader's IP address and the time of opening.
- **Note:** X previews already skip burn-on-read posts for this reason (`src/social.rs:176`).
- **Fix:** skip card pictures when `priority::is_burn(p)`. Check the server's own link-preview pictures (`metadata.embeds`) at the same time.

## Info

3. **Sealed burn posts keep their card text in memory.** `seal_if_burn` (`src/priority.rs:425-433`) clears the message, files and embeds but not `props.cards`. I found no place that shows it: the sealed row returns early, and the list, notification and search paths check `is_burn`. Fix: add `p.props.cards.clear()`.
4. **A lost reply when scheduling can cause a duplicate.** `src/scheduled.rs:324-327` says "Could not schedule the message" even after a timeout, when the server may have stored it. The text stays in the box, so the user may send it as well. Fix: use the `refused()` distinction that `post_failed` already uses, and say "may have been scheduled".
5. **Quadratic scan in X preview decoding.** `src/social.rs:78`: `rest.find(';')` searches the whole remainder for every `&`. The reply is capped at 64 KiB and decoded on a background thread, so the cost is small. Fix: search only the first 11 bytes.
6. **The public link may point anywhere.** `src/api.rs:1205-1208` accepts any http(s) address from the server and copies it to the clipboard. A hostile server could hand out a phishing link to be shared. The server's site address can legitimately differ from the one you connect to, so accepting this is reasonable. Showing the host in the "copied" note would help.
7. **X lookups are on by default.** Links to posts seen in private channels and direct messages are sent to `publish.x.com` with the reader's IP address. This is documented in the README and help, and can be switched off. Recorded so the default stays a deliberate choice.

## Looked at, nothing to report
- **X previews:** the link is rebuilt from checked parts, the host is fixed, the reply is shown as plain text only, and size and concurrency are bounded.
- **WebSocket proxy tunnel:** `wss` only, TLS to the server inside the tunnel, TLS to an `https` proxy before credentials are sent, bounded reply, and no proxy for a plain `http` server.
- **Upload streaming:** symlinks refused, length fixed, and a file changed during upload is rejected.
- **Update download:** address allow-list on every redirect, size cap, SHA-256 check and a private folder. Nothing calls it yet, and the code says the install step must verify again.
- **Admin statistics:** server text is cleaned, the team id is checked, and customer email and license id are not read.
- **Also:** browse channels, the permalink join confirmation, channel switching, ephemeral notes, bot cards, and rate-limit and reconnect waits.

## Earlier findings
- 2026-12-22 finding 1 (burn-on-read draft saved to disk) is fixed: the setting now stays with the draft and that text is not written.
- `mtl-uaka`, `mtl-nfu1` and `mtl-wsqc` are still open.

## Not checked
- **Real server behaviour,** especially whether scheduled messages keep the burn type, and Windows or Linux runtime behaviour.
- **Not read:** `sidebar.rs`, `composer.rs`, `teams.rs`, `rowcache.rs`, `recent.rs`, `categories.rs`, `mediathreads.rs`, `emoji.rs`, `dialog.rs`, `a11y.rs`, `demo.rs`.
- **Only searched or partly read:** `ui_compose.rs`, `ui_thread.rs`, `admin/list.rs`, the end of `admin/stats.rs`, and the refactored Admin Users, Teams and Channels pages.
- **Out of scope or unchanged:** the video sandbox, and open beads beyond their titles. CI, hooks, packaging and `update-core` showed no changes in the diff.
