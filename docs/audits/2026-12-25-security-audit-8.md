# Security audit 8, 2026-12-25

Read-only audit of `next` at `28b7fc0`, covering code merged since security audit 7 (`23a50eb`; the merges end with PR 115): the LaTeX and PDF helper programs, sound files, custom colours, live connections to other servers, server removal, username change, the new Admin console pages, deletes missed while offline and the test-server harness. The standing risks were checked again. Model: `claude-opus-5-6`.

**0 Critical, 0 High, 0 Medium, 2 Low, 4 Info. Nothing urgent.** No way was found for a message, a file or a server to run code in the app, or to get one server's token to another. Both Low findings are second lines of defence: they matter only after a helper has been taken over through a memory bug, and none is known. Their mechanisms were checked on macOS 27 with a small stand-in program under the same limits (not committed); no helper was actually taken over.

`tools/audit.sh` passed (exit 0): cargo audit (1691 advisories, 693 dependencies) reported no failures, cargo deny reported advisories, bans, licenses and sources ok, and the third-party notices are up to date. It still warns `advisory-not-detected` for four ignore entries (`deny.toml:10-13`).

## Low

### 1. The PDF helper keeps files the app had open, and neither its sandbox nor its limits cover them
- **Where:** `pdf-helper/src/main.rs:85` (`lock_down`), `src/video.rs:73` (`sandboxed`, whose comment says only the three pipes pass).
- **Cause:** as in `mtl-dgup` (video helper): macOS graphics code opens its shader caches without close-on-exec, so every child gets them read-write. The LaTeX helper closes them, the PDF helper does not.
- **Attack:** a PDF that takes over the renderer could change those caches, which programs outside the sandbox read. Whether that leads further was not examined.
- **Checked:** `lsof` shows an extra open file inside the real helper under the app's profile. A stand-in with the same profile and limits read that file and changed it through a memory mapping. A plain write was refused (`RLIMIT_FSIZE` 0).
- **Fix:** close everything above stderr first, as `close_inherited` in `latex-helper/src/limits.rs` does, in one shared function for all helpers. Test with an extra open file. Bead `mtl-dghe`.

### 2. The LaTeX helper does not use the sandbox macOS has, and is held by little on Linux and nothing on Windows
- **Where:** `src/latex.rs:184` (`command`), `latex-helper/src/limits.rs:85` (`set`). Leaving out the sandbox was a recorded decision (`docs/decisions.md`, "LaTeX, no sandbox profile"); this finding asks to change it.
- **What a helper that was taken over could do:**

| System | Still possible | Not possible |
|---|---|---|
| macOS | delete files and change their permissions by name (checked); probably talk to system services (not tried) | open files or sockets (checked); the three system programs tried (`rm`, `launchctl`, `sh`) started but aborted at once (checked) |
| Linux (read, not run) | delete, rename, link and change permissions; signal the user's processes; start a statically linked program; where the system allows tracing between a user's processes (Yama off), read or change the app's memory, tokens included | open files or sockets |
| Windows (read, not run) | everything the user can: files, network, the app's memory | start another process; use more than 512 MB |

- **On every system** it can draw a false picture for later formulas.
- **Is shipping it on Linux and Windows acceptable?** Yes, while the setting is off by default. RaTeX's vendored parser has no `unsafe`; what remains is in general libraries (SIMD, hash tables, allocation) that see numbers derived from the formula, with fonts that are built in. The app checks every answer. Earlier reviews and this one found only resource bombs, and the limits hold those. It should not be on by default there before a real sandbox exists.
- **Fix:** on macOS start it through the PDF helper's profile. The real helper started and drew a formula that way once reading `/dev/fd` was allowed too (checked). On Unix also set `RLIMIT_FSIZE` 0 and `RLIMIT_NPROC` 0 (on Linux after its thread has started, because threads count), and `no_new_privs` on Linux. Let `mtl-buuh` (on by default?) wait for the sandbox on Linux and Windows. Bead `mtl-30fx`.

## Info

3. **Marking an OAuth app as trusted does not repeat where access goes** (`src/admin/oauth_apps.rs`, `form_view`): the question lists only changed fields, so "Trusted: Yes" comes without the callback addresses, although they are in the form behind it. Adding them would help. No bead.
4. **Stale comments about `unsafe`:** `taskbar-badge/src/lib.rs:6` and `url-handler/src/lib.rs:6` list three or four crates; it is six (table below). No bead.
5. **The release's check of the signed PDF helper stops before its sandbox** (`tools/sign-macos.sh`): without arguments it ends with code 2 before `lock_down`. If the lock-down failed in a signed build, previews would fail closed. No bead.
6. **One person can hold back new formulas for a channel:** five formulas that end the helper within a minute pause drawing for a minute. Known and accepted in `docs/decisions.md`. No bead.

## `unsafe` in the workspace

The app crate has `#![forbid(unsafe_code)]` (`src/main.rs:3`), as do `update-core` and `update-tool`. `signin-helper` has none.

| Crate | Blocks | Judgement |
|---|---|---|
| `latex-helper` (`limits.rs`; the rest is `deny`) | `quit`; the counting allocator; `close_inherited`; the Windows job object; one test | Sound. The allocator passes calls on unchanged or ends the process; descriptors are closed before anything else is opened; the signal handler only calls `_exit`. |
| `pdf-helper` (`main.rs`) | `take`; the counting allocator with `realloc`; signal handlers; `setrlimit`; `socket` and `fork` self-test | Sound. The forked child only calls `_exit`; a failed `realloc` is counted back. |
| `video-helper` (`main.rs`, `session.rs`) | opening the input with options; plain reads of FFmpeg structs; the allocation limit; colour conversion | Changed only in which lists of formats are passed; the rest was not read again in full. |
| `url-handler` | AppKit messages, two added delegate methods, the URL handler | Unchanged; signatures match their type strings. |
| `taskbar-badge` | Windows overlay icon | Unchanged; buffers outlive the calls. |
| `spell-win` | Windows spell checker (four calls) | Unchanged; each string is freed once. |

## Where the app starts programs

| Program | Found by | Environment |
|---|---|---|
| `matterless-latex` | next to the app only | cleared |
| `matterless-pdf`, `video-helper` | next to the app only, macOS only, path checked, under `/usr/bin/sandbox-exec` | cleared (PDF: plus one fixed variable) |
| `matterless-signin` (Linux) | next to the app only | inherited (a window needs it) |
| `ps`, `xattr`, `open`, `codesign` | absolute path | cleared for `xattr` and for opening files; inherited for `ps`, `codesign` and the restart after an update |
| `reg.exe` | system folder | inherited |
| `explorer`, `xdg-open` | by name, so through the PATH | inherited; unchanged since audit 1 |
| the update's own programs and self-check | the installed or staged copy | not changed in this range |

No helper is looked for in the PATH, the working folder or a variable. The search in parent folders exists only in test builds. Arguments are numbers and fixed words.

## Where hostile bytes are read

- **In a helper:** LaTeX source, PDF files, video and sound.
- **In the app:** JSON, Markdown (`pulldown-cmark` and the vendored viewer), link previews and cards, pictures and custom emoji (PNG, JPEG, GIF, WebP through `image`), pasted themes, and text drawn with fonts. Fonts are bundled or the system's, never from a message. The picture decoders are the largest such surface; they did not change in this range.

## Looked at, nothing to report
- **LaTeX limits:** 30,000 random formulas from 48 pieces went through the release helper: none ended it, each answered well within a second. The app checks size and length before it makes a picture; a random number ties each answer to its request.
- **PDF:** 1,500 damaged copies of a small file (text, font, compressed picture): no crash code, no slow one. Nothing is downloaded before **Preview**; closing the viewer, signing out or switching ends the work and drops the file.
- **Sound:** the added formats count only for the player, after a click; posters keep the old list. Covers are never decoded; the resampler's output is capped.
- **Other servers' connections:** each has its own client, address and token, and its events carry its address. Notes for unlisted servers are dropped, ids are checked, text is cleaned, burn-on-read text is not shown, and notifications are limited per server. A click opens only a message link on that server. A 401 stops the connection after one later retry.
- **Removing a server:** the token is read and deleted on a thread; meanwhile no switch and no second removal. A failed delete keeps the entry, a failed sign-out is told. The session file is locked while it is rewritten. This fixes audit 7's finding 3.
- **Tokens and logs:** no redirects, no proxy for plain http. None of the app's messages to stderr prints a token.
- **Custom colours:** only four colour forms are read, 8,000 bytes at most. The warning that names a disguised link's target, errors and **Reset** are kept readable whatever is pasted.
- **Username:** checked by the server's rules; an answer with another name is not called a success.
- **Admin pages:** OAuth secrets sent with every read are dropped at once; a new one is shown once and does not survive a sign-out. Plugin ids are checked before they go into a path, and removal asks for the name. Token revocation is counted first and needs REVOKE. Rights over roles, outside servers and others' agents need GRANT; guests get only the web console's list. Scheme writes check first that nothing changed.
- **Missed deletes:** the answer can only remove messages, and the set of deleted ids is bounded.
- **Test server:** bound to 127.0.0.1, `curl` never uses a proxy, tests refuse any other host (fixes audit 7's finding 4).
- **Packaging:** the new helpers are signed before the app, with the hardened runtime and no entitlements. No signing, tag or draft check was weakened. The PDF helper is not in the Windows and Linux packages. Update signature code did not change.
- **Tests:** `tools/check.sh` passes, as do the tests of both helpers and the changed modules.

## Earlier findings
- Audit 7: 1 (`mtl-gchi`), 2 (`mtl-krqj`), 3 (`mtl-qhjn`), 4 (`mtl-o29h`) and Info 5 (`mtl-n0x3`) are fixed in the code; Info 8 (comment in `release.yml`) too.
- Still open: `mtl-zina`, `mtl-dgup`, `mtl-oh3`, `mtl-6s1f`, `mtl-2a45`, `mtl-82u0`.

## Not checked
- Nothing was run on Windows or Linux: what is said about them comes from reading.
- No real or test Mattermost server was used, the app's window was not opened and the real keychain was not touched. Server endpoints were not compared with the server's source again.
- `hayro`, RaTeX's layout crate and the other new dependencies were not read in source, only searched for `unsafe`. The changes in `vendor/ratex-parser` were read in its README, not line by line.
- The random inputs were few and simple; they are no replacement for a real fuzzer.
- Read only in part: `schemes.rs`, the webhook, command and bot pages, the tests, accessibility changes, `THIRD-PARTY-NOTICES.md`. The image decoders, link filtering, update installer and sign-in helper did not change and were not read again in full.
