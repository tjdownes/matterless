# Feature Specification: Installers for Windows, macOS and Linux, and a signed self-updater

Status: draft (owner decisions 2026-12-20: all three platforms together; Windows MSI; Linux AppImage + .deb; signed update manifest; Apple Developer account for RadioDig for macOS signing).

## User story

An end user downloads one file for their system, installs it like any other app, and from then on matterless tells them when a new release exists and upgrades itself when they accept.

## Phase 0: make the app run on all three (blocks everything else)

Today only macOS is real. Known macOS-only parts, each needs a portable path or a documented, safe fallback:
- `video-helper` runs ffmpeg under `sandbox-exec` with `/opt/homebrew` paths (`src/video.rs`). Windows and Linux need another sandbox (Linux: bubblewrap or seccomp/landlock when available; Windows: restricted token / job object) or video off until it exists. FFmpeg must ship inside the installer (licence check: LGPL build, `ffmpeg -L`; bead mtl-ehk).
- Downloads use `/usr/bin/xattr` quarantine and `/usr/bin/open` (`src/files.rs`): Windows needs Mark-of-the-Web (zone identifier stream) and `explorer`/`ShellExecute`; Linux `xdg-open`.
- `url-handler/` is Apple events only: Windows registry scheme + single-instance handoff; Linux `.desktop` MimeType + single instance.
- Dock badge, notification click, YouTube web view (wry), clipboard file paste, keychain (`keyring` already cross-platform).
- CI builds and tests on `windows-latest` and `ubuntu-latest` as well as macOS before any packaging.
- Licence audit for Linux/Windows targets (bead mtl-53n).

## Phase 1: installers (built in CI from a tag, one workflow)

- **macOS**: signed, notarized `.dmg` (drag to Applications) containing `matterless.app` (universal or arm64 + x86_64), FFmpeg bundled; Developer ID Application signing with hardened runtime and `notarytool`. Credentials are GitHub Actions secrets that only the owner creates; Claude never sees or stores them.
- **Windows**: `.msi` (WiX Toolset, per-user install by default, no admin needed; Start-menu shortcut, `mattermost://` scheme, upgrade code stable so MSI major upgrades replace the old version). Ships **unsigned for now** (owner, 2026-12-20: SignPath's application asks for an established project reputation, which matterless does not have yet; revisit when it does, or use Azure Trusted Signing or a Certum open-source certificate). The plan below is for SignPath when approved: the certificate is issued to "SignPath Foundation", signing runs through SignPath's GitHub Action with a manual approval per release. Until SignPath approves the project, builds ship unsigned (SmartScreen warns).
- **Linux**: `.AppImage` (self-contained, supports in-place update) and `.deb` (Ubuntu/Debian; desktop file, icon, `mattermost://` handler). x86_64 first; aarch64 later.
- Each release attaches the installers, a `SHA256SUMS` file and the signed update manifest.

## Phase 2: update check and self-update

- On start and every 24 h (and from About > Check for updates) the app fetches `latest.json` from the GitHub release assets over HTTPS: version, per-platform download URL, SHA-256, size, release notes, and an **ed25519 signature** over the manifest. The public key is compiled into the app; the private key lives only in a CI secret and offline backup, never in git.
- Rules: verify signature, then version strictly newer (semver) than the running one (no downgrade), then download to a private temp dir with a size cap, verify SHA-256, then install. Any failure leaves the installed app untouched and shows one plain line. Redirects only to the release host allow-list. No update traffic carries the user's server, token or identity.
- UI: a quiet banner "matterless X.Y.Z is available: What's new / Update now / Later"; "Skip this version"; a Settings switch for the check (default on) and a "never update automatically, only notify" mode. The user always accepts the install; nothing installs silently.
- Install per platform: macOS replaces the app bundle from the verified signed DMG/zip and relaunches (needs the new bundle to carry the same Developer ID team); Windows runs the downloaded MSI (major upgrade) with a restart prompt; AppImage replaces itself (atomic rename); `.deb` installs show "download and open" or a polkit/`apt` hint instead of root-escalating inside the app.
- Pure, tested logic in `src/update.rs` (manifest parse, signature check, version compare, URL allow-list); network on the bounded pool; one event family in `drain`.

## SignPath Foundation requirements (from signpath.org/terms, a draft; recheck before applying)

- OSI-approved licence for everything shipped, no proprietary parts, actively maintained, already released in the form to be signed (0.4.0 is on GitHub; a Windows build must exist first).
- Obligations: a "Code signing policy" page (README or project site) with the exact sentence "Free code signing provided by SignPath.io, certificate by SignPath Foundation", team roles, and a privacy statement (matterless sends nothing but Mattermost API calls to the user's own server, plus the update check); product name and version metadata set identically in each build; an uninstaller (MSI provides it); MFA on SignPath and GitHub; sign only matterless binaries (bundled FFmpeg is upstream and stays unsigned, or is signed by its own source).
- Open: they review "reputation and control" at the start and may decline without appeal; a one-person project (author and approver the same person) is not addressed in the terms: ask SignPath support when applying. The apply form, review time, GitHub Action details and whether MSI plus exe both need signing were not readable: confirm on signpath.org/apply and their docs.
- The owner applies (account, MFA, form); Claude prepares the policy page, metadata and workflow.

## Security notes (project tenets)

Updater is the highest-risk code in the app: signature before anything is written to the install location, bounded size and time, no shell interpolation, no `unsafe` in the app crate, rollback if the new version fails its first launch (keep the previous bundle one release back). Key rotation plan: the manifest can name a next key signed by the current one. Release workflow permissions minimal; actions pinned by SHA; secrets only on tag builds of the protected branch.

## Open questions for the owner

- Apple: which Developer ID certificate and notarization credentials will be added as GitHub secrets (an App Store Connect API key is preferred over an app-specific password)?
- Does the repository get its own update key now (Claude generates the pair locally, owner stores the private key and adds the secret)?

## Known limits

None built yet. Nothing in this spec has been verified on Windows or Linux.
