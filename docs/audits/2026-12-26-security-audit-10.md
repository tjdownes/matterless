# Security audit 10, 2026-12-26

Read-only audit of `next` at `a5bfea04`, the tree that 0.6.0 will be built from. Scope 1 is everything merged since audit 9: `git diff c228ec59..a5bfea04` (PRs 141 to 157, 208 files, +20,697/-9,843 lines). Scope 2 is the release as a whole: updates, workflows and packaging, helper programs, TLS, tokens, what reaches the disk, `unsafe`, dependencies. The unmerged offline cache and file browser branches are not part of it. Model: `claude-opus-5-6`.

Threat model: the server and everything it sends, integrations, preferences and the update manifest are hostile; so are other local users and programs; a TLS-inspecting company gateway may sit in between.

**0 P1, 1 P2, 0 P3, 5 Info. Nothing in the code blocks 0.6.0.** I found no way for a message, file, form, link, preference or server to run code in the app, write outside the chosen folder, get one server's token to another host, or install an unsigned or older update, and no new way to lose a draft or a message. The P2 is a setting on GitHub that only the owner can change; it should be done before the tag.

Tools:
- `tools/audit.sh`: passed (exit 0). cargo audit checked 691 dependencies against 1,691 advisories and reported nothing; cargo deny reported advisories, bans, licenses and sources ok; the third-party notices are up to date. It still warns `advisory-not-detected` (Info 3).
- `tools/check-secrets.sh --all`: passed (exit 0).
- `cargo test --workspace`: passed on macOS. Ignored tests, among them those that need a server, were not run.

## Release blockers

**None in the code.** Before the `v0.6.0` tag is pushed:
1. Finding 1 (`mtl-rp1r`): move the Apple signing secrets. It does not change what users get in 0.6.0, so it is not a blocker in the strict sense, but `docs/releasing.md` asks for it before the first tag and it is a short job.
2. Already known: the manifest workflow has never been run (`mtl-f5ec`, P1, needs `next` on `main`). Until it has worked once, that installed copies can be updated from a release is proven only by tests and by reading.

## P2

### 1. The Apple signing secrets are not behind the owner's approval
- **Where:** GitHub settings. `gh secret list` shows `APPLE_TEAM_ID`, `MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD`, `NOTARY_ISSUER_ID`, `NOTARY_KEY_ID` and `NOTARY_KEY_P8` as repository secrets. With `--env release` it shows only `UPDATE_SIGNING_KEY`. `docs/releasing.md:98` and the comment at `.github/workflows/release.yml:25` both say the six belong in the environment.
- **Trigger:** whoever can push a branch (a stolen write token, a compromised tool or agent on the owner's machine) pushes a workflow that reads them. Nobody is asked: the approval and the branch rule of the `release` environment guard only what is stored in it. A pull request from a fork cannot do this.
- **Result:** the Developer ID certificate with its password, and the notary key: malware signed and notarized under the owner's name until Apple revokes them. It is not an update for existing users; that also needs `UPDATE_SIGNING_KEY`, which is in the environment.
- **Checked:** both lists, the environment's rules and the workflows, read-only. No workflow was pushed to prove it.
- **Fix (owner):** set the six in the `release` environment from the originals (GitHub does not show a stored value), delete the repository copies, look at both lists again. No workflow change is needed. Bead `mtl-rp1r`. `mtl-2a45` is the other half: who can get a run in that environment approved.
- **Blocks 0.6.0:** no, but do it before the tag.

## Info

2. **GitHub settings around the tag.** There is no rule that protects `v*` tags, although `docs/releasing.md:98` asks for one. `main` has no required checks, any action may be used, and pinning by commit is a habit here, not enforced. There is one collaborator, so this matters only with a stolen token. Belongs to `mtl-2a45`; no new bead.
3. **All four ignored advisories in `deny.toml:8-11` match nothing** (RUSTSEC-2026-0192, -0370, -0371, -0372), as in audits 8 and 9. An entry that is not needed would hide the advisory if it applied again. No bead.
4. **`Cargo.toml` still says 0.5.0.** `tools/check-tag.sh` refuses a tag that does not match, so it cannot be forgotten silently.
5. **Known limits of burn-on-read clean-up, written in the code:** the lists of burned ids and files are cleared past 5,000 entries, and a message of my own that burns while the connection is down and its channel is not open is not cleaned up (`src/main.rs:1550`). Memory only.
6. **On Windows the formula helper still has no sandbox** (`mtl-2aon`, open). The video and PDF helpers refuse to run without one.

## What held up

Release:
- **Updates:** the public key in `src/update_key.rs` is a real one. The signature is checked before the manifest is parsed, the version must be newer than this one, and the manifest must not be older than the last one seen. Addresses are rebuilt from fixed parts and redirects follow a short list of hosts. The file goes to a random owner-only folder; its size and hash are checked again right before use. macOS also requires the same team and app id and puts the old app back on failure; Windows starts the system's own installer; on Linux the package is handed to the system's installer.
- **Workflows:** every action is pinned to a commit, build tools are pinned by checksum, there is no `pull_request_target`, inputs reach scripts through `env:` and never as text in a `run:` line, and permissions are minimal. A pull request from a fork reaches no secret. `attach-release.sh` now refuses a stray file (audit 9, info 5). The manifest job builds nothing and trusts the installers in the draft release, so whoever can write releases is trusted.
- **macOS packaging:** with `REQUIRE_SIGNING=1` nothing can be skipped quietly; every library and helper is signed with the hardened runtime, and the helpers are started once in their sandbox. The Windows installer is per user and starts only our own program.
- **TLS:** the system's verifier everywhere, no switch to turn it off, no redirects on requests that carry a token, no proxy for plain http.
- **Helpers:** each proves its sandbox before it reads a byte, except the Windows formula helper (Info 6). Memory, processor time and file size have hard limits; codecs, formats and protocols are on allow-lists; crash reports are off; inherited files are closed. The sign-in window keeps nothing on disk and allows no downloads, new windows, permissions or full screen.
- **Tokens:** in the keychain, or in an owner-only file with the development switch. `forget.json` is written before the keychain is touched, so a failed deletion is tried again. A 401 deletes the saved sign-in only when it is Mattermost's own "session expired" answer, so a gateway cannot sign anyone out. No token or message text reaches a log.
- **Dependencies:** `unicode-normalization`, `wayland-client` and `wayland-protocols` became direct dependencies and were in the tree already. `vendor/egui_commonmark` and its backend differ from the published 0.27.0 only by the documented changes.

Changes since audit 9:
- **Burn-on-read:** both findings of audit 9 are fixed (`mtl-2pd6`, `mtl-vsfb`). All events that carry whole posts from a list, search, page or live message are sealed in one place (`App::seal_event`). The ones it leaves alone were checked one by one: a revealed post is kept only while its deadline runs, the Threads window and notifications use fixed words, and a team event carries no text. Drafts and recall never write a burn-on-read text to the disk.
- **Sign-out:** `start_over` builds a new state and carries over only named, device-wide fields. Late answers of the old session are dropped, and pasted pictures and opened copies are deleted.
- **Drafts:** `decide()` never empties a box with unsent words of mine without keeping a copy, also when the server sends deletions or older versions.
- **REST split:** ids are checked before they go into a path, answers are capped, errors are read by status only.
- **Settings from outside:** the account theme accepts only colours, checks the length before parsing and corrects unreadable pairs. Time zone names are looked up only in the built-in rules. The KDE file must be a regular file of at most 64 KB and gives only short plain values.
- **Security window:** a new token's secret is shown once and not logged; a sign-in made with a token cannot rotate itself; lists stop at 500.
- **Single sign-on:** app and sign-in window share one rule: same origin, no user name in the address, exact path, our token and code exactly once.
- **Typed confirmations** use the raw username, and another word when the name has invisible or look-alike characters. Rights answers are numbered, so an old one cannot give rights back.
- **Names from servers** in the accessibility tree are flattened and cut. Links in a channel header go through the same warning as links in messages.
- **A lead that did not hold:** `Cmd::BrowseChannels` drops numbers below the highest seen, which would hang the window after a sign-out if the count restarted. It does not: `next_seq` counts for the whole process.

## `unsafe`

Forbidden in the app (`src/main.rs`), `update-core` and `update-tool`; none in `signin-helper`. Every other block, by line; I judge all of them sound:

| Where | Lines | What it does |
|---|---|---|
| `taskbar-badge/src/lib.rs` | 101, 110, 117, 125, 152 | Windows calls with buffers of fixed size on the stack; 101 (clock format) is new |
| `url-handler/src/lib.rs` | 37, 49, 59, 69, 88, 97, 100, 122, 137, 147, 150 | Objective-C messages on the main thread; methods are added with matching signatures (147 has no `SAFETY` comment) |
| `spell-win/src/lib.rs` | 17, 30, 41, 61 | COM spell checker |
| `latex-helper/src/heap.rs` | 29, 34, 70-88 | the counting allocator, passes on to the system's; now shared by the helpers |
| `latex-helper/src/inherited.rs` | 13, 17 | closes inherited files before anything else is open |
| `latex-helper/src/limits.rs` | 83 (146 in a test) | limits of the process |
| `latex-helper/src/sandbox.rs` | 18, 22, 37, 39, 84, 125-137 | starts the sandbox and tries forbidden calls to prove it |
| `pdf-helper/src/main.rs` | 65, 170 | limits, alarm |
| `video-helper/src/limits.rs` | 42, 48 | limits |
| `video-helper/src/main.rs` | 72, 148, 166, 231, 238, 394 | plain reads of FFmpeg structures, allocation cap, own error stream, alarm |
| `video-helper/src/session.rs` | 146 | plain read of the start time |
| `video-helper/src/scale.rs` | 69, 84, 89, 100, 108, 140 (184, 218 in tests) | FFmpeg scaler; freed once, sizes checked before |

## Earlier findings
Closed since audit 9: `mtl-2pd6`, `mtl-vsfb`, `mtl-tyze`, `mtl-hxf4`, `mtl-g0d9`, `mtl-lxop`. Still open and relevant to security: `mtl-f5ec`, `mtl-2a45`, `mtl-2aon`, `mtl-c0gk`. Also open for a release, but about licences: `mtl-zn3a`.

## What was read
- **In full (without tests):** the update code and tools, all workflows, the release scripts named above, the packaging scripts for Windows and Linux, `src/api/media.rs`, `src/api/live.rs`, `src/store.rs`, `src/userdirs.rs`, `src/wlidle.rs`, `src/draftsync.rs`, `src/worker/run.rs`, `src/instance.rs`, the sandbox and limit code of the helpers, `signin-helper`.
- **As changes only:** most other files of `src/` that changed, among them `src/admin/`, `security.rs`, `servers.rs`, `serverprefs.rs`, `osprefs.rs`, `files.rs`, `scheduled.rs`, `channels.rs`, `notifprefs.rs`, `threads.rs` and the split-off modules.

## Not checked
- **Not run:** nothing on Windows or Linux (their sandboxes, installers, Wayland and KDE code were only read), no server, no app window, no real keychain, no release workflow. No fuzzing. No throw-away test was needed for a finding.
- **CI for `a5bfea04`** had no result yet when this was written.
- **Read in part:** `src/main.rs`, `src/worker.rs` and `src/ui_*.rs` (changes only, long lines cut at 360 characters), `src/helper.rs` (first half), `video-helper/src/session.rs` (all but the end), and the changes in `drafts.rs`, `categories.rs`, `teamdlg.rs` and `picker.rs`.
- **Not read:** `packaging/windows/test-install.ps1`, `tools/ffmpeg-notices.sh`, `tools/check-helpers.sh`, `tools/testserver`, most test code (`src/testserver`, `src/admin/testserver`, `src/demo.rs`, `src/perfbench.rs`), `THIRD-PARTY-NOTICES.md`, `assets/`, the specs, and the source of dependencies (FFmpeg, WebKitGTK, hayro, RaTeX beyond its vendored parser in audit 9, `image`).
