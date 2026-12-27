# Performance audit, 2026-12-22

Read-only audit of `next` at `55476ff`. Findings 1, 2, 3 and 5 are fixed (PR 48). Finding 4 (binary size) is open (bead mtl-torq).

**Performance audit of `origin/next` (55476ff) against the 0.5.0 base (a0a8093).** Ordinary frames did not regress, but three features break a budget or add many more requests.

Measurements are release-mode, headless, on an M5 Max with load average 11-17, one run each, so treat differences under 30% as noise.

## Findings, ranked

**1. P2: webhook pictures are refetched over and over** (`main.rs` `evict_pictures`, `MAX_PICTURES = 16`)
- Override icons share the 16-slot cache with attached pictures.
- Test: 200 webhook posts, scrolled through 4 times.

| Distinct icons | Picture fetches | Held in cache |
|---|---|---|
| 8 | 8 | 8 |
| 30 | **748** | 21 |

- Each fetch is a request to the server's image proxy, or to the third-party host when the server has no proxy. Icons can also push out attached pictures.
- Fix: give `icon:` and `direct-icon:` keys their own larger cap, since they are decoded small.

**2. P2: opening a channel sends many more requests** (`history.rs` `load_rights_for`, `ui_center.rs` `want_burn_info`)
- A first visit now queues 4 commands instead of 2 (measured).
- From the code, that is about 7 HTTP requests instead of 2 on a public or private channel: 4 for rights and 1 for the member count. A direct message makes about 5.
- Rights and member count are cached for 5 minutes, so a quick return sends 2 commands again.
- The 4 rights calls run one after another on one of the 6 pool threads.
- Fix: keep `/users/me` and the team membership for the session (the `shortcut:` comment there already says so), leaving 2 rights calls per channel.

**3. P2: a crafted message with `#` can stall a frame past 16 ms** (`markdown.rs:331`)
- For every `#`, the code lowercases all text back to the previous whitespace, so the cost grows with the square of the length.

| 16k-character message | `prepare` time |
|---|---|
| normal text with hashtags | 0.23 ms |
| `(#aaa` repeated, no spaces | **15.7 ms** |
| `(#ab` repeated, no spaces | **18.6 ms** |
| same shape without `#` | 0.06 ms |

- Folding does not help, because the whole text is still prepared. The result is cached, but the cost returns on each visit to the channel. Several such messages add up, and slower machines will be worse.
- Fix: check each whitespace-delimited chunk for `://` or `www.` once, not once per `#`.

**4. P3: the release binary is further over its 25 MB budget**
- It is 28.4 MB now against 26.7 MB at 0.5.0 (+1.7 MB), with `strip` already on.

**5. P3: the ignored test `perf_scenes_idle` now fails**
- The `card` scene wakes every 30 s even when unfocused (`profile.rs:352`, so "last online" stays current).
- The wake-up looks intended. The test's list of allowed exceptions needs updating.

**6. P3, only at extremes**

| Case | Cost |
|---|---|
| 50 drafts of 16,000 characters each | change check 0.14 ms every frame; 0.48 ms per keystroke |
| same, with the Drafts list open | frame 0.69 ms against 0.36 ms |
| 100 failed sends in one channel | frame 0.54 ms |
| 500 failed sends | frame 1.48 ms (rows are not culled or capped) |
| long Markdown header and purpose, scrolled out of view | +0.1 ms (already marked `shortcut:`) |

None of these needs work now.

## Unchanged or healthy
- **Steady frame:** 0.35-0.36 ms at 500 posts, 1.0 ms at 10,000 posts, 0.70 ms for a sidebar of 3,500 channels.
- **Same as 0.5.0:** window drag, cold channel open (4-7 ms), threads, dialogs, motion and startup.
- **Themes and unread filter:** Dark, Denim and Quartz all draw in 0.36 ms. "Filter by unread" draws in 0.24 ms.
- **Events:** 4.9 µs each, against 4.5 µs before.
- **Memory:** process size is about 4 MB higher in the 10,000-post test (45 against 41 MB). Per-channel UI state does not grow faster.
- **Idle requests:** 9 commands in 10 minutes, as before.

## Not measured
- A real window, GPU or vsync.
- A real server or network, so HTTP counts in finding 2 come from the code.
- Windows and Linux, including the single-instance listener and launcher badge.
- The new away/online reporting over the WebSocket. From the code, it sends about one small message a minute while you are active.
- Admin pages with real data (the fetch code is paged, with no per-row requests), sidebar drag-and-drop, the server-category sidebar, and skin-tone rendering beyond the emoji picker dialog.
