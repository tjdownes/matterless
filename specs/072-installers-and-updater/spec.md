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

## Phase 1a status (macOS dmg) and the FFmpeg decision

Written 2026-12-20, not yet run on GitHub: `tools/bundle-macos.sh` (app, FFmpeg libraries inside), `tools/sign-macos.sh` (Developer ID signing, dmg, notarization, verification; dry mode without credentials), `.github/workflows/release.yml` (tag or manual run, signed on a macOS runner, draft release). How to use them: `docs/releasing.md`. Verified locally without credentials: the bundle, the dmg contents, the sandboxed helper running from the bundled libraries, and the hardened-runtime finding below. Not verified: the Developer ID signing, notarization and the workflow itself (only a real tag or manual run can).

**The finding (measured on macOS 27 with Homebrew FFmpeg 9.1).** `video-helper` links seven FFmpeg libraries by absolute `/opt/homebrew/opt/ffmpeg/lib` path; with their dependencies that is 19 libraries, 38 MB. (1) A helper that keeps those paths and has the hardened runtime is refused by dyld ("code signature not valid for use in process": library validation). (2) Even unhardened, the sandbox profile (`src/video.rs`) allows reading only `/opt/homebrew`, so a Mac without Homebrew FFmpeg has no video at all. The app itself needs no entitlements: its web view (WKWebView through wry) renders in Apple's own processes, and it uses no JIT.

**Options.** A: bundle the libraries in `Contents/Frameworks`, relink them to `@rpath`, sign all with the same Developer ID so library validation passes (no entitlement). B: sign the helper without the hardened runtime: notarization refuses it (every executable must have the hardened runtime), so B is not available; the fallback below is the only exception. C: build a small decoder-only LGPL FFmpeg from source and link it statically into the helper (no libraries to ship at all).

**Decision: A now, C later.** A works with what exists and keeps the build short; the sandbox profile also allows `Contents/Frameworks`. Its cost is size (the dmg is about 30 MB) and licence weight: Homebrew's FFmpeg is GPL-3.0-or-later with x264 and x265 (GPL-2.0-or-later), which is compatible with this GPL-3.0-or-later work but needs source offers and carries HEVC/H.264 patent baggage (see `docs/licence-audit.md`). C (bead mtl-ff4v.12) removes all of that and is what Windows and Linux need anyway (mtl-ff4v.1). Limits of A: the Homebrew version on the release runner decides what ships (not pinned); the libraries are not user-replaceable (library validation), which LGPL-2.1 libraries (lame, mpg123) normally want, so the source offer says how to rebuild (done); the signed helper's start is checked by the script (exit 2 means it reached `main`; a refused library aborts with 134). The bundled libraries carry the minimum macOS of the build machine (`minos`, 27.0 here; the runner's on CI), higher than the app's 11.0: on an older macOS only video is lost. **Not demonstrated:** the same-team path itself. Signing a copy ad hoc with `--options runtime` is refused too (ad hoc has no team id, "different Team IDs"), so only a real Developer ID run proves option A; the script's helper start test and the fallback below guard it. **Licence decision (owner TJ Downes, 2026-12-20): ship the GPL build with notices and a source offer.** The bundled Homebrew FFmpeg (9.1, `--enable-gpl --enable-version3`, `ffmpeg -L`: GPL version 3 or later) and its 12 formulae are compatible with this GPL-3.0-or-later app. Done: `tools/ffmpeg-notices.sh` generates `THIRD-PARTY-FFMPEG.md` (libraries, licence SPDX, texts) and `SOURCE-OFFER.md` (source URLs and sha256, FFmpeg configuration, three-year offer, how to rebuild or replace given library validation); `bundle-macos.sh` puts both in `Contents/Resources`; the dmg root has a `Licenses` folder that `sign-macos.sh` checks; the release workflow fetches the source archives and attaches them with the offer; the About window shows the notices. Option C (bead mtl-ff4v.12) stays open as the later size and licence improvement. Engineering compliance, not legal advice. **Fallback** if library validation still refuses on the first real run: `HELPER_DISABLE_LIB_VALIDATION=1` signs the helper only with `com.apple.security.cs.disable-library-validation` (the helper runs under `sandbox-exec` with read-only access to its own libraries, so the exposure is small), notarization accepts it.

## Security notes (project tenets)

Updater is the highest-risk code in the app: signature before anything is written to the install location, bounded size and time, no shell interpolation, no `unsafe` in the app crate, rollback if the new version fails its first launch (keep the previous bundle one release back). Key rotation plan: the manifest can name a next key signed by the current one. Release workflow permissions minimal; actions pinned by SHA; secrets only on tag builds of the protected branch.

## Open questions for the owner

- Apple: which Developer ID certificate and notarization credentials will be added as GitHub secrets (an App Store Connect API key is preferred over an app-specific password)?
- Does the repository get its own update key now (Claude generates the pair locally, owner stores the private key and adds the secret)?

## Known limits

Phase 1b (Windows) is written but not yet run in CI: `packaging/windows/matterless.wxs` (WiX 4.0.6, per-user MSI, stable UpgradeCode, Start-menu shortcut, LICENSE and THIRD-PARTY-NOTICES.md next to the exe, no video helper), `build.ps1` (msi, portable zip, `SHA256SUMS-windows`), `test-install.ps1` (silent install, major upgrade, uninstall) and `.github/workflows/package-windows.yml` (pull requests touching the packaging build and test it; a `v*` tag attaches the files to the draft release). Unsigned (`SIGN_WINDOWS` switch, see `docs/releasing.md`). The MSI does not register `mattermost://` yet: the app does not yet read a URL argument or enforce a single instance on Windows (bead mtl-ff4v.13 does that, then registers the scheme under HKCU); the exe carries no embedded icon yet (the shortcut and the Apps list use `assets/logo/app-icon.ico`).

Phase 1a (macOS) is written but not yet run in CI. Nothing in this spec has been verified on Windows or Linux. The macOS dmg is arm64 only (the video sandbox profile allows only `/opt/homebrew`, Apple silicon); an Intel or universal build is not planned.
