# Security audit, 2026-12-20

Branch `chore/security-audit-2026-12-20`, cut from `next` at c947df0. Report only: no source file was changed. It extends
[2026-12-20-ponytail-audit.md](2026-12-20-ponytail-audit.md) (which looked mostly at structure and speed) with a security reading of
the files that audit did not open, plus a second pass over the paths where hostile data enters.

**Result in one line:** no Critical and no High finding. The code is unusually defensive (every id is checked before it enters a URL,
every decoder has hard limits, the video decoder runs in a sandbox, links are filtered, secrets go to the keychain). What is left is
3 Medium, 10 Low and 10 Info items. The Medium ones are a privacy default, a best-effort safety flag on received files, and the
absence of any dependency-advisory check.

## Threat model

| Who | What they control | Trust |
|---|---|---|
| The Mattermost server | every REST answer, every WebSocket frame, the server's config answer (`HasImageProxy`), preferences, notify props, metadata, previews | semi-hostile. It already sees all messages and can read the sign-in it is given; the app must still never let it reach the local machine, other servers, or the token's use on another host |
| Other users on the server | message text, names, emoji names, file names and bytes, link-preview pages (via the server's crawler), reactions, typing events, attachments | hostile |
| Web sites that a message links to | the picture or page behind a link | hostile |
| Other local users and programs | files in `~/Library`, the temp folder, the clipboard, Apple events (`mattermost://`), the Downloads folder | not trusted. Same-user malware is out of scope except where the app makes it worse |
| The user | their own files, paste and drop | trusted, but can be tricked into opening or attaching things |

## Method

- Read the files the previous audit did not: `api.rs`, `categories.rs`, `store.rs`, `files.rs`, `attach.rs`, `worker.rs`, `mediathreads.rs`,
  `media.rs`, `video.rs`, `video_proto.rs`, `video-helper/src/main.rs`, `webplayer.rs`, `extlink.rs` and `url-handler`, `linkguard.rs`,
  `markdown.rs`, `text.rs`, `embeds.rs`, `permalink.rs`, `commands.rs`, `notify.rs`, `admin/`, `jumbo.rs`, `format.rs`, `serverprefs.rs`,
  `tools/bundle-macos.sh`. Others skimmed (see the coverage table).
- Read the dependency code that decides security behaviour: `ureq` 3.6.0 (body limits, gzip, redirects, proxy), `egui` 0.38
  (text edit persistence), `keyring` 4.2.
- Grepped every `format!` that builds a request path; every `Command::new`, `fs::`, `unsafe`, `eprintln!`, `{:?}`; every
  `OpenUrl` producer; every string slice by byte index.
- `cargo clippy -p matterless` with `indexing_slicing`, `string_slice`, `unwrap_used`, `expect_used`, `panic` turned on; `cargo test -p matterless`
  (454 passed, 3 ignored, 17 s); `cargo tree` for OpenSSL, `ring`, `tokio` and git sources on macOS; `Cargo.lock` source check.
- No network call, no sign-in, nothing installed. `cargo audit` and `cargo deny` are **not installed** (`command -v` finds neither), so
  no advisory database was checked. That is finding 2.

## Findings, ranked

Counts: Critical 0, High 0, Medium 3, Low 10, Info 10 (23 in all). Finding 2 overlaps the existing bead `mtl-a6b` (release profile, CI and `cargo audit`, from the ponytail audit).

### Medium

**1. Link pictures load straight from other sites by default, when the server says it has no image proxy** (`src/embeds.rs:316-323`, `src/worker.rs:253`, `src/api.rs:664`, `src/api.rs:362`, `src/settings.rs:101,607`; default asserted in `src/settings.rs:841`)
- **What this is:** After sign-in the app asks the server `GET /config/client` and, if `HasImageProxy` is `"false"`, sets `NO_PROXY`. In that mode a
  link preview picture (and any `image` embed) is fetched by this computer straight from the third-party site, without a click, because
  `ask_before_direct_pictures` defaults to `false`. A YouTube card thumbnail always loads without a click.
- **Problem:** The rest of the app is strict about "nothing is loaded because of a message" (`markdown.rs:90` turns every image into a link). This default
  breaks that rule for any server without a proxy, which most self-hosted servers are. The fetch uses only public addresses, port 443, no token, no
  redirects (good), but the other site still learns the reader's IP address, the time they read the message, and a fixed client string (`ureq/3.6.0`).
- **Exploit scenario:** A user on a self-hosted server posts a link to `https://evil.example/post`. The server's link preview reads that page's
  `og:image` (`https://evil.example/p.png?...`). Every client that scrolls to the message fetches it. The attacker sees who read it, when, and from where.
  A hostile server can also turn this on for any client by answering `HasImageProxy: "false"`.
- **Fix:** Default `ask_before_direct_pictures` to `true` (one click per picture, as it is for servers with a proxy), keep the setting, and say so
  in the first-run help. If the project wants the official web app's behaviour, make it an explicit choice at first sign-in. Update the test
  at `settings.rs:841`, `docs/help.md` and the CHANGELOG with it.

**2. No dependency advisory check, no CI, and the video decoder library is whatever Homebrew has** (`Cargo.toml`, `Cargo.lock` with 641 entries, `tools/bundle-macos.sh:19-20`, no `.github/`)
- **What this is:** The app links ureq, rustls, image, png, gif, zune-jpeg, image-webp, pulldown-cmark and about 350 more crates. The video helper links
  FFmpeg from `/opt/homebrew`, whatever version is installed.
- **Problem:** `cargo audit` and `cargo deny` are not installed on this Mac and nothing runs them. A new advisory in an image decoder, a TLS crate or FFmpeg
  would go unnoticed. These are exactly the components that parse hostile bytes. I cannot name a current advisory from memory for the locked versions
  (they are newer than what I know); that is the point: nobody is checking.
- **Exploit scenario:** A decoder bug is published for `image-webp` or an FFmpeg demuxer. A user posts a crafted file. The app never learns it needs updating.
- **Fix:** Ask the owner to install `cargo-audit` (and optionally `cargo-deny`) on the build machine; do not install them from this session. Run
  `cargo audit` before each release and weekly, add a `deny.toml` that bans git sources and unknown registries, and record the FFmpeg version the
  release was built and tested with (`ffmpeg -version`) in the release notes. Add a one-file CI that runs `cargo test --locked` and `cargo audit`.
- **If we skip it:** Known holes ship silently.

**3. The macOS "downloaded" flag is set after the file is in place, by a spawned tool, and a failure is ignored; Open trusts the file name only** (`src/files.rs:117-170`, `src/files.rs:261-274`, `OPENABLE` at `src/files.rs:27`)
- **What this is:** `save_file` writes the file, renames it into place, and only then runs `/usr/bin/xattr -w com.apple.quarantine` on it. If that
  fails the result is dropped (`let _ =`). "Open" then calls `open <path>` for pictures, PDF, text, media and `.docx/.xlsx/.pptx`, decided by the
  extension only.
- **Problem:** The quarantine flag is the thing that makes Gatekeeper and Office Protected View treat the file as downloaded. For a moment the
  file exists without it, and if the tool call fails (path, sandbox, missing tool) it never gets it, with no sign to the user. The extension
  allow-list does not look at the content: a legacy Word file named `report.docx` is still opened by Word.
- **Exploit scenario:** An attacker posts `invoice.docx` that is really an old-format document with a macro. The user clicks Open. If the flag was not
  set, Word shows the normal macro prompt instead of Protected View. (The `docs/help.md` says a failure is silent; the risk is real, just documented.)
- **Fix:** Set the attribute on the temporary file before the rename, using `libc::setxattr` or an `objc2`/`NSURL` resource value
  (`NSURLQuarantinePropertiesKey`) instead of a child process; if setting it fails on macOS, refuse "Open" and tell the user (Save still works).
  Check the first bytes of an Office file are a ZIP (`PK\x03\x04`) before opening a `.docx/.xlsx/.pptx`, and a PDF starts with `%PDF`.
- **If we skip it:** One click on a crafted file runs with weaker protection than the user expects.

### Low

**4. An attached file can be swapped for a symlink between attach and upload** (`src/attach.rs:114-134` checks, `src/attach.rs:166-188` reads, `src/worker.rs:784`)
- **What this is:** `add` refuses a symlink with `symlink_metadata`. The upload thread, up to minutes later when 3 uploads are already running, calls
  `open(path)` and follows links.
- **Exploit scenario:** A local user with write access to the folder the file came from (a shared or temp folder) replaces the file with a link to
  `~/.ssh/id_ed25519`. The user's own process uploads it to the channel. Needs a local attacker who can write where the user attaches from.
- **Fix:** Open with `O_NOFOLLOW` (add `0x100` to the existing `custom_flags`, next to `O_NONBLOCK`), and keep the check that the opened handle is a regular file.

**5. The Apple event URL goes into an unbounded queue before it is length-checked** (`src/main.rs:4901-4908`, `url-handler/src/lib.rs:34-41`, `src/extlink.rs:13-18`)
- **What this is:** The callback sends the raw string over an unbounded channel. `extlink::accept` (2048 bytes, no control characters) runs later, on the UI thread.
- **Problem:** Any local program, or any web page that launches a `mattermost://` link, can send events with huge strings or very many events.
  The queue and memory grow until the UI drains it. The focus-steal rate limit (5 s) is applied, but not a size or count limit. A web page can also make a
  signed-in app jump to a channel or a message (read-only, same server only; `permalink::open_link` never joins or posts).
- **Fix:** In the callback drop anything over `extlink::MAX_LEN` and keep only the latest (use a `Mutex<Option<String>>` instead of a channel). One line.

**6. A hostile server can make the client use unbounded memory or requests** (`src/worker.rs:23` unbounded `Sender<Evt>`; `src/api.rs:1224` 4 MiB per WebSocket message; `src/main.rs:1893-1897`, `2215-2216`, `3339-3360`)
- **What this is:** Live events go into an unbounded channel. Each WebSocket message may be 4 MiB. `lookup` records every unknown user id in `asked` (a set that
  only grows) and sends all pending ids in one `POST /users/ids`. A `typing` event with a fresh user id causes a lookup.
- **Exploit scenario:** Only the server itself can forge user ids in `typing`/`status_change` events, so this is a hostile-server case, not a hostile-user case.
  A hostile server can fill client memory and send a very large lookup body. Users cannot do this.
- **Fix:** Use `sync_channel(4096)` and drop typing and status events when it is full; cap the lookup batch at 100 ids per request and the `asked` set at a few
  thousand. Messages above the server's 16,383-character limit can be cut when displayed.

**7. Link-card titles are not covered by the "this link goes somewhere else" prompt** (`src/embeds.rs:163-171`, `src/markdown.rs:343`, `src/main.rs:646-647`)
- **What this is:** `markdown::disguised_links` only watches links written in a message. A server preview card draws `hyperlink_to(title, url)`, where the
  title comes from the third-party page.
- **Problem:** The page sets `og:title` to `https://paypal.com/login` and the link goes to `evil.example`. The card does show the real host in its
  header line, which limits the damage, but the one-click prompt is skipped.
- **Fix:** In the card branch call `markdown::disguised_links` logic on `(title, url)` (the `disguises` function) and insert it into `v.guard`. Four lines.

**8. Drafts and recent searches are written to disk in clear text by default, and the README says otherwise** (`src/store.rs:10-36`, `src/drafts.rs:31`, `README.md:98`, `docs/help.md:56`)
- **What this is:** `config.json` (0600 in a 0700 folder, atomic write, good) holds up to 50 unsent messages of 16,000 characters and the last searches. "Keep drafts"
  is on and "Stay signed in" is on by default.
- **Problem:** A password or private text typed into a message box and not sent stays on disk, readable by any process that runs as the user and by a
  backup. The project rule says "no secrets in plain files". The README security note says the settings file "holds only the server address and username",
  which is no longer true (`docs/help.md` is correct).
- **Fix:** Fix the README sentence now. Consider default-off for drafts of direct messages, or a first-run note. Keep the 30-day expiry.

**9. The video sandbox is good but wider than needed, and its limits are best effort** (`src/video.rs:48-60`, `62-66`, `122-135`, `244`)
- **What this is:** The profile text is `(deny default)` plus: exec of the helper; read of `/usr/lib`, `/System/Library`, cryptexes, dyld, and **all of**
  `/opt/homebrew/{lib,opt,Cellar}`; `(allow file-read-metadata)` and `(allow sysctl-read)` with no path filter; one mach service; signal to self. No network,
  no file write, no fork. Memory is checked by polling `ps` every 250 ms; there is a wall-clock timeout; no `setrlimit`.
- **Problem:** Review of the exact text found no escape: nothing grants `network*`, `file-write*`, `process-fork`, `iokit`, `mach-lookup` beyond libinfo,
  or `/Users`. The wide parts are: (a) a compromised helper can `stat` any path on the disk (names, sizes, times) and send that back inside a frame, (b) it can
  read every Homebrew package file, (c) a fast allocation (within 250 ms) can exceed the 1.5 GiB RSS check, (d) `sandbox-exec` is marked deprecated by Apple.
- **Fix:** Replace `(allow file-read-metadata)` with `(allow file-read-metadata (subpath ...))` for the same list; narrow to the actual FFmpeg dylib
  directories (`otool -L video-helper`); set `RLIMIT_CPU`/`RLIMIT_AS` in the helper at start (it already has an `unsafe` island). Note the deprecation in
  the README and plan the move to an App Sandbox XPC service for a signed build.

**10. The WebSocket ignores the proxy settings that the REST client honours** (`src/api.rs:337-341`, `src/api.rs:1230-1251`)
- **What this is:** `ureq` reads `HTTPS_PROXY`/`ALL_PROXY` from the environment (`Proxy::try_from_env`). `ws_connect` opens a plain `TcpStream` itself.
- **Problem:** On a network that forces a proxy (or a user who sets one for privacy), REST goes through it and the WebSocket does not: the live
  connection (with the token in its first frame) bypasses the user's policy, or fails on a network that blocks direct connections. Also, DNS lookup for the
  WebSocket has no timeout (documented shortcut at `api.rs:1229`).
- **Fix:** Either document that the WebSocket is direct, or send the WebSocket through the same proxy with an HTTP CONNECT, or turn the env proxy off for
  the app's REST agent too (`.proxy(None)`) so the behaviour is the same and can be stated.

**11. Decoding hostile pictures can reach several hundred MB at once** (`src/media.rs:33-34,48-82`, `src/mediathreads.rs:60-70`)
- **What this is:** Limits are enforced before decoding (bytes, sides, allocation). A `PICTURE` may be 4096x4096 (67 MB decoded, plus the RGBA copy and the
  thumbnail work). Three direct-load threads and the attached-picture thread can run at the same time.
- **Problem:** Several crafted 4096x4096 files in view at once give a few hundred MB for a moment. No crash, but a memory spike on a small machine.
- **Fix:** Lower `PICTURE.max_side` to 3000 (the preview from the server is at most 1920 wide, per `api.rs:807`), or decode through one shared semaphore.

**12. A link whose shown text contains a login (`paypal.com@evil.com`) is treated as pointing at `evil.com`, so no prompt appears** (`src/markdown.rs:375-398`, `named_host`)
- **What this is:** The disguised-link check takes the host of the shown text and compares it with the destination host. For `[https://paypal.com@evil.com](https://evil.com)` the text parses to user `paypal.com` and host `evil.com`.
- **Problem:** Both hosts equal `evil.com`, so `disguises` says no. The reader sees "paypal.com" first. The app already treats a login inside a destination as a disguise (`safe_url`); shown text with a login is the same trick.
- **Fix:** In `named_host`, return the text as "disguised" (or its first label as the host) whenever the parsed shown text has a username or a password. Fold into the small-hardening bead.

**13. Server error text is shown in the status line without cleaning or a length cap** (`src/api.rs:874-880` `explain`, `src/api.rs:419-423` login, `src/main.rs:3679-3682`, drawn at `src/main.rs:3759` and `4417`)
- **What this is:** A refused request becomes `"{status}: {server message}"`. `Evt::Err` puts it straight into `self.status`, which is drawn every frame. Many other sites do call `clean_to(&e, 200)`; these do not.
- **Problem:** A hostile server (or a hostile proxy in front of it) can answer any failing call with a `message` of up to 10 MB (the `ureq` JSON default). The label is laid out on every frame, so the window freezes. The text can also carry bidi overrides and control characters, which the project strips everywhere else.
- **Fix:** Clean and cut once, in `explain` and in the login error: `crate::clean_to(msg, 200)`. One line each; every caller then gets safe text.

### Info

**14.** `Cargo.toml` has no `[profile.release]`. The app depends on `catch_unwind` around decoders and jobs (`mediathreads.rs`, `worker.rs:66,214`); adding `panic = "abort"`
later would silently remove that protection. Set `panic = "unwind"` explicitly with a comment, and add a test that fails if the profile changes.

**15.** The bundle is signed ad hoc, without the hardened runtime, and not notarised (`tools/bundle-macos.sh:55-56`). Documented. It means keychain access is tied to the
exact binary (the app asks again after a rebuild), and anyone can inject a library into the process. Fine for "my own Mac"; needed before giving the app to others.

**16.** `CFBundleURLTypes` registers `mattermost://` (`tools/bundle-macos.sh:44-47`). Any other app can register the same scheme; links (host, team, post id: no secret) then go to
that app. Nothing to fix; mention in help.

**17.** The Admin console decides what to draw from the server's own `roles` string (`src/admin/mod.rs:22-32`, `perms.rs:36-45`). A hostile server can claim `system_admin` and
see the menu. That only reveals UI: the server enforces. Today every page is a placeholder and `confirm.rs` is `#![allow(dead_code)]`. When writes are added:
build each path with `safe_id`, send the confirmation's server name, and keep the typed-word rule for destructive actions.

**18.** The password and MFA code are held in `String`s and moved by value (`src/main.rs:3747`); they are not zeroed after use. The token is plain `String` in the client and in
the `Evt::Session` message. Normal for this kind of app; a `zeroize`-based wrapper would cost a dependency. No action.

**19.** Early upload (`attach.rs`, `worker.rs:779`) puts a file on the server as soon as it is attached; removing the card does not delete it (documented in `docs/help.md:187`).
A user who attaches the wrong file has already sent it to the server. Mention in the file-card tooltip.

**20.** Message text keeps U+200E/U+200F (left/right marks) and U+061C, which scripts need (`text.rs:27-29`); the hostile ones (overrides, isolates, zero-width) are removed.
A name has them all removed. The Info is that a message can still contain a mark that reorders neutral punctuation.

**21.** Notification text is the first 120 cleaned characters of the message, titled with the sender's name (`main.rs:2884`). Any user can therefore put text into a macOS
notification banner. Same as every chat client; no fix.

**22.** The Apple event handler types both arguments as `&AnyObject` (`url-handler/src/lib.rs:28`). If AppKit ever passed nil for the reply descriptor, forming a Rust reference from it would be undefined behaviour. I could not confirm from Apple's documentation that `replyEvent` is never nil. `_reply` is unused, so typing it `Option<&AnyObject>` (and `event` too) costs nothing. No other soundness problem found in that crate.

**23.** Wording: Settings, Security tab says "This app never asks for or stores your password" (`src/settings.rs:631`). The sign-in window does ask for it (it is never stored). Say "never stores". Also, avatar requests are not cancelled when a row scrolls away: demand is bounded (only visible rows ask, 20 new per frame, one fetch thread, 300 kept), so this is waste, not a storm.

## Verified safe (checked and found sound)

**Transport and secrets**
- TLS: `ureq` uses `RootCerts::PlatformVerifier` (`api.rs:339`, `364`); the WebSocket uses `ClientConfig::with_platform_verifier()` (`api.rs:378`). No `danger_*`,
  `disable_verification`, or `accept_invalid_certs` anywhere (grep over `src`, `video-helper`, `url-handler`). Test `certificates_are_verified_against_the_os_store`
  (ignored by default, needs the internet) covers the bad-cert cases for both stacks.
- Plain http only for `localhost`, `127.0.0.1`, `[::1]` (`normalize`, `api.rs:318-334`); a server address with a login, query or fragment is refused. `http://localhost.` and
  `http://127.0.0.1.nip.io` are refused (checked by reading the host match).
- Redirects: `max_redirects(0)` on both agents (`api.rs:340`, `365`); the image proxy path sets `max_redirects_will_error(false)` and reports a redirect as an error without following it
  (`api.rs:840-844`). Every authenticated URL is `self.base` plus a fixed path (grep of all `agent.get/post/put/delete` calls); the one full URL
  (`proxied_image_at`) is built from `self.base` by `embeds::proxy_urls`. The token cannot reach another host.
- Token in logs: no `Debug` derive on `Client`, `Cmd` or `Evt` (only `Key`, `Draft`, `Drafts`, which print a character count). The only `eprintln!` calls print a byte count,
  the word "queued/rejected", or a host name, and only with `MATTERLESS_DEBUG` set. Server error text is shown, not the request. The token is sent over the WebSocket in the first frame,
  never in a URL.
- Body limits: `ureq` read helpers have a 10 MB default after decoding (read in `ureq-3.6.0/src/body/mod.rs`: "The limit counts bytes returned after all decoding"), so a gzip bomb is
  bounded; every binary read sets its own limit (`avatar`, `emoji_image`, `file_preview`, `proxied_image`, `file_bytes`, `download_to`). WebSocket: 4 MiB message, 1 MiB frame, 30 s read
  timeout, three silent periods end the connection. JSON depth: serde_json's default 128.
- Config and token storage: `write_private` makes the folder 0700, opens the temp file with `create_new` and mode 0600, flushes for the sign-in file, renames, and removes the temp on failure
  (`store.rs:146-178`). Keychain use through `keyring`. `MATTERLESS_TOKEN_FILE` and `MATTERLESS_NO_KEYCHAIN` are opt-in, documented in README and help, and "off wins over file" (tested).
  The saved token is looked up by the typed server string, so a changed `config.json` cannot send a saved token to another host.
- `egui` text boxes: the password field is `.password(true)`, and egui does not persist text or undo history (`serde(skip)` on the undoer, read in `egui-0.38.1/src/widgets/text_edit/state.rs`).

**URL building and ids**
- Every id from the server goes through `safe_id` (ASCII letters, digits, `-`, `_`, at most 64) or `valid_emoji_name` before it is put in a request path (grep of every
  `format!("/...{}")`; the categories, teams, files, threads, emoji and admin builders all call it). Query values that are free text use `form_urlencoded`. Upload file names go in the query
  with `Url::parse_with_params`. WebSocket events are checked with `safe_id` before they become app events (`post_change_event`).
- Preferences: only six known `(category, name)` pairs are read, values at most 32 bytes, and none of them can turn on direct picture loading (`serverprefs.rs:18-25,120-130`).

**Links, text and the renderer**
- Only `http`/`https` links without a login can open (`markdown::safe_url`), in normalised form, filtered once per frame after every window that can draw a link
  (`main.rs:3773-3792`; the filter runs after `youtube_sync`, `take_links`, `guard_links` and the link prompt). `mattermost://` links from messages are never handed to the system (`permalink::take_foreign`).
  A command's `goto_location` must be this server or `https` and is always asked about (`commands.rs:106-121`, `linkguard.rs:79-100`).
- The "link hides its address" prompt compares hosts after the URL parser has turned IDN into punycode, so look-alike letters differ; the prompt shows the punycode host, not the decoded one;
  `www.` is ignored on both sides. Not covered: shown text that itself contains a login (finding 12). A link text that does not look like an address ("Docs") is deliberately not checked.
- Hostile characters: bidi controls, isolates, zero-width, tag characters, soft hyphen, Braille blank and the like are removed from names and messages (`text.rs`), including the plain-text path (`main.rs:646`).
- Markdown: depth limit 12, table limit 300 cells / 20 columns (hostile input is shown as a code block), more than 8,000 characters is drawn plain, images are rewritten as links on the parsed form and
  re-checked after every other rewrite (test `no_message_can_contain_an_image_after_prep`), `@name` and `~channel` rewrites skip code, links, HTML and definitions. Test `pathological_inputs_stay_fast` exists.
  Clippy flagged 40 string-slice sites; I checked the ones in `markdown.rs`, `jumbo.rs`, `main.rs:435-439`, `youtube.rs:89`, `searchq.rs:139`, `settings.rs:158`, `permalink.rs:132`: all slice at a position the parser,
  `find`, `char_indices` or an ASCII prefix check gave, so none can split a character.
- Panic surface: outside tests there is one `unwrap_err` and no `unwrap()`/`expect()` on any server-controlled value (clippy `unwrap_used`, `expect_used`, `panic` over the app crate).

**Files, clipboard, processes**
- Saved file names: `safe_name` strips path parts (both `/` and `\`), control and bidi characters, leading dots, reserved Windows names, over-long names (by characters and bytes); the file is made with `create_new`
  (never overwrites or follows a link), 0644, never executable, by temp file and rename (`files.rs:54-156`). Stale temp files and open-folders are swept only when the whole name matches, the kind matches, it is not a link, and
  the owner is the user (`sweep`).
- "Open" works from a private 0700 folder made with `DirBuilder` (not recursive, fails if it exists), allow-list of extensions, programs and scripts only get "Save" with a warning, `Command::new("open").arg(path)` with no shell,
  the dangerous list includes `svg`, `html`, `webloc`, `terminal`, `command`.
- Pasted images: PNG encoded from RGBA after a pixel count limit (32 M) and a size check, saved in the cache folder with mode 0600 in a 0700 folder with `create_new`; only files under that folder are ever deleted by the app (`is_pasted`
  refuses `..`). Finder file lists from the clipboard are absolute only and counted before the disk is touched; symlinks and folders are refused at attach time (see finding 4 for the re-check).
- Child processes: `sandbox-exec`, `ps`, `xattr`, `open`, `explorer`, `xdg-open`, all with an absolute or fixed name, arguments as an array, no shell, `env_clear()` for the video helper.

**Decoders and the video helper**
- Pictures: only PNG/JPEG (+GIF/WebP when the caller allows), byte cap, side cap, allocation cap before decode; WebP checks sides and 3x canvas size itself because the library does not; GIF canvas, frame (150) and total memory (32 MB)
  budget with rolling shrink; animated emoji 40 frames. Every decode call is in `catch_unwind` (`mediathreads.rs:25-30`, `guarded`). Link pictures from other sites: https, port 443, domain name only (no IP literal, no
  `.local`/`.internal`/`.lan`...), resolved addresses filtered by `public_ip` (v4 private, loopback, link-local, CGNAT, doc ranges, v6 outside 2000::/3, 6to4, Teredo), connected to exactly those addresses (no rebinding gap),
  `proxy(None)`, 8 s, no token (`api.rs:343-372`).
- Helper replies are length-checked before any texture is made: `validate_reply` requires `p.len() == 16 + w*h*4` for a frame (w, h within what was asked and at most 2048, pts in range), whole stereo frames (multiple of 8 bytes, at most 16,384) for audio, 16 KiB for text, exact shapes for end markers; `read_msg` refuses a payload over 17 MiB before allocating; a frame or audio reply before the metadata, a second metadata, or a seek marker newer than the last ask ends the session (`video.rs:361-419`). The frame queue is bounded (about 96 MB) and the helper is killed on silence or memory. `ColorImage::from_rgba_unmultiplied` is only fed buffers the app built itself (`media::Rgba`, sizes at most 1024 on a side), so its length assertion cannot be reached from helper or server data.
- Video: the helper gets bytes on stdin only (never a path or URL), FFmpeg `format_whitelist`, `codec_whitelist`, `protocol_whitelist=crypto`, `max_streams`, `max_pixels`, probe limits, `av_max_alloc`, 64 MiB input, 30 s self-exit,
  replies validated by `validate_reply` (sizes, pts range, payload cap 17 MiB) before use. The `unsafe` in the helper is a few struct reads and two swscale calls, each with a comment. `helper_path` canonicalises and refuses
  `"`, `\` and newline before the path enters the profile text.
- Apple event handler (`url-handler/src/lib.rs`): `define_class!` with the right selector signature, main-thread marker checked, handler leaked on purpose, `Option<Retained<..>>` for nullable returns, `OnceLock` callback set once. I found no
  soundness problem that I could prove; the unverified nil-argument assumption is finding 22 and the unbounded queue is finding 5.
- WebView (YouTube): incognito, devtools off, no IPC handler, no custom protocol, no init script, new windows denied, permissions denied, downloads cancelled, navigation limited to exact hosts over https without port or login
  (`youtube.rs:150-162`), page can only be asked the playback time and the answer is parsed as a number.

**Status, mentions, avatars**
- Custom status (`custom_status.rs:1-200`): the raw string is parsed only up to 4,096 bytes, the emoji must pass `valid_emoji_name` (plus the fixed skin-tone suffix) before it can reach a URL, the text is cleaned and cut to 100 characters, `expires_at` is read with `parse_from_rfc3339` (no panic path; Go's zero time and anything unreadable mean "no time"), others' statuses are capped at 500, and date arithmetic uses `checked`/`latest()` fallbacks.
- Mention matching (`notify.rs:140-262`): at most 50 keywords of 64 characters from the server's `mention_keys`, only the first 20,000 characters of a message are scanned, words over 256 bytes are skipped; cost per message is linear.
- Sidebar avatars: only rows drawn on screen ask (`categories.rs:962`), the ids pass `safe_id` inside `Client::avatar`, duplicates are dropped by the map entry, at most 20 new requests per frame, one fetch thread, at most 300 decoded avatars kept, eviction never touches rows drawn in the last 3 frames, a failed fetch is remembered as missing (not retried every frame).
- Settings from the server: only the six known preferences with allowed values (`serverprefs.rs`); settings load is lenient (a bad value gives the default, never a failure).

**Build and supply chain**
- No `build.rs` in the workspace's own crates. The macOS dependency tree has 320 crates, 48 of them with build scripts (among them `ffmpeg-sys-next`, which runs `pkg-config` and `bindgen`/`clang-sys` against the FFmpeg and libclang found on the build machine, `aws-lc-sys` and `ring`, which compile C, and `objc2`, `winit`, `wry`, `rfd`, `mac-notification-sys`). Their behaviour depends on the build machine's environment (`PKG_CONFIG_PATH`, `FFMPEG_DIR`): build on a clean account. `Cargo.lock` is committed and `bundle-macos.sh` builds with `--locked`; all 641 entries come from crates.io (no git, path-outside-repo or patch sources); there is no OpenSSL in the macOS tree.

**Concurrency**
- Pool: fixed threads, bounded queue (256), a panic is caught and reported, jobs of a signed-out session are skipped; uploads (3) and downloads (4) are capped by `IN_FLIGHT` and `busy`; `once()`/`Reset` frees the slot on every path
  (tests exist). Answers carry `life`/`epoch`/`attempt` numbers and are dropped when stale. No race found that moves data across sessions in the code I read; the open bead `mtl-3pp.3` is about the part I did not trace (`drain`).

## Coverage table

| File | Coverage |
|---|---|
| `src/api.rs` | read fully (production code; tests skimmed) |
| `src/store.rs` | read fully (production code, lines 1-378; tests skimmed) |
| `src/files.rs` | read fully (lines 1-640; tests and the rest of the window code skimmed) |
| `src/attach.rs` | read fully (lines 1-326; tests skimmed) |
| `src/worker.rs` | read fully (lines 1-822; tests skimmed) |
| `src/mediathreads.rs` | read fully |
| `src/media.rs` | read fully (lines 1-300) |
| `src/video.rs` | read lines 1-470 (spawn, sandbox profile, session, reader loop); tests skimmed |
| `src/video_proto.rs` | read fully (production code; tests skimmed) |
| `video-helper/src/main.rs` | read fully |
| `video-helper/src/session.rs` | skimmed (unsafe block and limits only) |
| `url-handler/src/lib.rs` | read fully |
| `src/extlink.rs`, `src/linkguard.rs` | read fully |
| `src/markdown.rs` | read fully (lines 1-470; tests skimmed) |
| `src/text.rs` | read lines 1-140 |
| `src/embeds.rs` | read lines 24-345; drawing helpers skimmed |
| `src/permalink.rs` | read lines 1-200 and `open_link`; rest skimmed |
| `src/commands.rs` | read lines 60-135 (outcome, goto); rest skimmed |
| `src/webplayer.rs` | read fully |
| `src/youtube.rs` | read parse/embed/nav functions; the drawing code skimmed |
| `src/categories.rs` | read lines 1-640 (parsing, request building, write queue, state machine); the drawing code (640-1000) and tests skimmed |
| `src/notify.rs` | read lines 1-470 (the tests below it skimmed) |
| `src/admin/mod.rs`, `admin/perms.rs` | read fully; `admin/confirm.rs` lines 1-80; `admin/pages.rs` skimmed |
| `src/jumbo.rs` | read fully |
| `src/format.rs` | read lines 1-330 (pure edits; no I/O); rest skimmed |
| `src/serverprefs.rs` | read lines 1-135 |
| `src/custom_emoji.rs` | read lines 1-80 |
| `src/recent.rs`, `src/desktop.rs` | read the parsing and the unsafe-free calls |
| `src/settings.rs` | read lines 1-260 and the Advanced and Security tabs (600-640); the drawing code and palette skimmed |
| `src/custom_status.rs` | read lines 1-200 (all parsing and body building); the dialog and tests skimmed |
| `src/player.rs`, `src/audio.rs` | skimmed (the video window UI; its input is the validated frames above); grep for `unsafe`, `fs`, process and `unwrap`: none outside tests. **Not read line by line** |
| `src/composer.rs` | read fully (no I/O; the draft has no character limit in the editor, so a huge paste is slow, which is the user's own input) |
| `src/icons.rs` | skimmed (pure painting from a fixed table; no input from outside) |
| `src/main.rs` | skimmed: `main.rs` read at the entry (`ui`, `drain` Session/Typing/Statuses, `lookup`, `on_posted`, uploads, external links, `main`); the rest of the 5,245 lines not read |
| `src/channels.rs`, `teams.rs`, `threads.rs`, `pins.rs`, `details.rs`, `profile.rs`, `searchq.rs`, `complete.rs`, `picker.rs`, `posts.rs`, `unread.rs`, `favorites.rs`, `notifprefs.rs`, `drafts.rs`, `emoji.rs`, `about.rs`, `a11y.rs`, `proto.rs` | not read beyond grep for ids in URLs, `unsafe`, process and file calls |
| `tools/bundle-macos.sh` | read fully |
| `tools/third-party-notices.sh` | grep only (offline, `--locked`, no network) |
| `Cargo.toml` (3), `Cargo.lock` | read; sources checked (all crates.io, no git or patch); `cargo tree` for OpenSSL, ring, tokio on macOS (none) |
| `README.md`, `docs/help.md` (security parts), `CHANGELOG.md` | read the parts that make security claims |

## Questions for the owner

1. Is default-on direct loading of link pictures (finding 1) a choice you want to keep? The official web app does the same, but this app's other rules are stricter.
2. May `cargo-audit` (and `cargo-deny`) be installed on this Mac? I did not install anything.
3. Which FFmpeg version is the helper built and tested against? The profile allows all of `/opt/homebrew/Cellar`.

## Not checked

- Anything not run against a live server (the TLS bad-certificate test is `#[ignore]` and needs the internet).
- The 4,000 lines of `main.rs` outside the paths listed, and the mid-size window modules in the last coverage row.
- The ad-hoc-signed bundle was not built or inspected (`tools/bundle-macos.sh` read only).
- Advisories for the locked dependency versions (no tool; see finding 2).
- Windows and Linux code paths (`cfg(not(macos))`): read where they sit next to macOS code, not tested.
