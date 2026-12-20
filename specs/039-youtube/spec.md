# Feature Specification: YouTube preview and in-app playback

**Feature Branch**: `feat/youtube` (bead `mtl-` "YouTube links")
**Status**: Implemented (playback not verified on a real screen: see Verification)

## Update 2026-12-20 (owner)

The owner wants the thumbnail on first load, and their server's image proxy cannot fetch it ("cannot be parsed"): a YouTube card falls back to `i.ytimg.com` by itself (that host sees the address), with no failure message under the card. Ordinary link cards keep the click-to-load direct option (FR-006).

## User Scenarios & Testing

### User Story 1 - A card for a YouTube link (P2)
1. A message whose text, or whose server link preview, has a YouTube video address shows a card (max 2): "YouTube (youtube.com)" or the server's site name, the title (server's preview, else "YouTube video"), a 16:9 thumbnail, a play button.
2. The server's own plain card for the same video is not drawn twice.
3. The thumbnail (`https://i.ytimg.com/vi/ID/hqdefault.jpg`, bars cropped) loads by itself but only through `GET {server}/api/v4/image?url=`. No proxy or a bad picture: black card, play button. No direct request to YouTube/Google, ever, before a click.

### User Story 2 - Play it in the window (P2)
1. Click the card: a player window (close button, Esc, click outside, "Open in browser", a line saying playback contacts YouTube and Google). One at a time; not opened over another window.
2. The player is `https://www.youtube-nocookie.com/embed/ID?autoplay=1&rel=0&playsinline=1[&start=N]` in a native child web view (`wry`, macOS WKWebView) placed over the window's reserved 16:9 rectangle every frame.
3. If the web view cannot be made: "Could not start the player" + the reason, and Open in browser still works.
4. On other systems a card click opens the browser (`markdown::filter_open_url` applies).

## Requirements
- **FR-001** Addresses: `https` only, no user info, no port, host exactly `youtube.com`, `www.`, `m.`, `music.youtube.com` or `youtu.be`; forms `/watch?v=`, `/shorts/ID`, `/embed/ID`, `youtu.be/ID`; id exactly `[A-Za-z0-9_-]{11}`; start time from `t=`/`start=` (`90`, `90s`, `1m30s`), at most 12 h, else ignored. Text scanning looks at the first 50 `https://` candidates.
- **FR-002** Web view security: private (non-persistent) data store; navigation handler (all frames, including redirects; the page's own sub-requests are not filtered) allows only `youtube-nocookie.com`, `www.youtube-nocookie.com`, `youtube.com`, `www.youtube.com`, `www.google.com`, `*.googlevideo.com`, `*.ytimg.com`, `*.gstatic.com` (https, no port, no user info) and `about:blank`/`about:srcdoc`; new windows denied; no download handler (wry cancels downloads); permissions denied; devtools off; no IPC handler, custom protocol, initialization script or custom user agent. Only the Referer header is set (the program's public source page), because YouTube refuses embeds that identify no page.
- **FR-003** The web view exists only in frames where the player window was drawn: it is created once the window has been laid out (second pass), repositioned each frame, and destroyed when the window is not drawn (closed, another window open, channel or team change, sign-out, login screen).
- **FR-004** Position math: egui points x interface zoom factor = the window's logical coordinates (origin: content area); non-finite or empty rectangles are not placed.
- **FR-005** Titles come from the already cleaned server preview text; ids are validated before use in any address.

- **FR-006** (link picture failures, owner feedback) A link-preview picture that the proxy could not give keeps its slot with the message "Your server could not fetch this picture (its image proxy may be switched off, ...)" and **Try again** (forgets both loads and the direct-load choice and fetches again at once). A second button **Load directly from <host> (that site will see your address)**, per click and per URL (cleared at sign-out), for any site: `https`, port 443, no user info, a domain name (no IP literal, `localhost`, single-label or `.local/.internal/.lan/.home.arpa...` names), a plain request without the Authorization header, no redirects, no environment proxy, 8 s, picture limits (PNG/JPEG, 8 MB, 4096 px), and a resolver (`api::PublicOnly`) that keeps only public addresses (`embeds::public_ip`: no loopback, private, link-local, 100.64/10, 192.0.0.0/24, 198.18/15, multicast, unspecified, reserved, unique-local, v4-mapped private, 6to4/Teredo/documentation) so the connection goes to the checked address. The server's image proxy answering with a redirect (proxy off) is its own error (`Client::proxied_image`) and is never followed. The "fetched by your server so that site does not see you" line is shown only before a proxied load. A YouTube card draws its black 16:9 picture, play button and title whatever the thumbnail does; the failure line sits under the card. State machine: `embeds::plan` (unit-tested), direct address check: `embeds::direct_ok` (unit-tested).

Known limit: on an IPv6-only network with DNS64/NAT64 (64:ff9b::/96) a direct load fails (refused as a non-public address); the proxy path is unaffected.

## Deviations from the brief
- A denied navigation is simply dropped, not opened in the browser: the navigation handler cannot tell a click from a page's own frame loading itself, and a page must not be able to open the browser on its own. "Open in browser" is the way out.
- `www.google.com` is the only Google page named (no `accounts.google.com`): sign-in inside the player is not supported.

## Verification
The player window does not mute or stop when the app is minimised (the view lives while the window is drawn). Unit tests: address parsing (look-alike hosts, schemes, ports, user info, ids, times), message scanning, embed/watch/thumbnail addresses, the navigation allow-list, the bounds math. NOT verified (no screen, no audio here): that the web view appears at the right place, that YouTube accepts the embed with the Referer (error 153 is possible), that the allow-list is wide enough for the player (ads), whether Esc works while the video has the keyboard (it probably does not: Close and click outside do), full screen inside the player.

## Out of scope (deferred)
Windows and Linux web views; playlists, live links and `/live/`; per-video chapters; a setting to turn the thumbnails off; seeing the thumbnail without an image proxy.

**Update (release review):** with `HasImageProxy == false` link pictures load directly by themselves unless Settings > Display > "Load link pictures straight from their sites when my server has no image proxy" is off (then a click per picture, `Plan::AskDirect`, `embeds::plan_no_proxy`, unit-tested). Direct loads run on a pool of 3 threads, 8 s each. The help names the hosts "Play here" contacts.
