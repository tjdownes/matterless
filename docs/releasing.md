# Releasing matterless

Status (2026-12-29): 0.6.1 was released on 2026-12-29 with these workflows: `release.yml` (macOS), `package-windows.yml` and `package-linux.yml`, then `manifest.yml` by hand, which attached the signed update manifest (`latest.json`, `latest.json.sig`). The by-hand keychain check of the offline copies (below) was not reported done for this release, and no installed 0.6.1 copy had been tried when it was published. 0.5.0 has no update check, so its users install the current release by hand. Nothing is published until a tag build succeeds and you publish the draft.

Examples below use `X.Y.Z`; the tag is `vX.Y.Z`.

## Cut a release

Once, before the next release (the owner's part, in the GitHub settings):

- **Move the six Apple secrets into the `release` environment** (bead mtl-rp1r; steps under "Secrets"). Only the `macos` job of `release.yml` uses them, and it already says `environment: release`.
- Environment `release`: remove `next` from its deployment branches (see "Risk to know"; dry runs then start from `main`), and add a rule set that protects `v*` tags (bead mtl-2a45).
- Settings > Actions > General > "Require actions to be pinned to a full-length commit SHA" (off on 2026-12-25), after a run of each workflow has been green. See "Pinned tools".

Then, for every release:

1. On a branch from `next`: set `version = "X.Y.Z"` in the 10 `Cargo.toml` files (the root, `latex-helper`, `pdf-helper`, `signin-helper`, `spell-win`, `taskbar-badge`, `update-core`, `update-tool`, `url-handler`, `video-helper`) and let `cargo build --workspace` update `Cargo.lock`. Never search and replace in `Cargo.lock`: eight crates of other people were at 0.5.0 too. In `CHANGELOG.md` rename `## Unreleased` to **`## X.Y.Z (date)`**, for example `## 0.6.0 (2026-12-31)`, and put a new, empty `## Unreleased` above it. The space after the version matters: `manifest.yml` looks for a line that starts with `## X.Y.Z ` and stops when there is none.
   - The section starts with **six short bullets for users**, before any other text: the app's update bar shows the first six lines of the notes, each cut at 120 characters. `update-tool` cuts the whole notes at 8,000 characters, so upgrade notes and known gaps come right after them and the long list last.
   - Refresh the numbers in `README.md` (`tools/stats.sh`), run `tools/audit.sh`, and compare Homebrew's FFmpeg and dav1d versions with `THIRD-PARTY-FFMPEG.md` ("Pinned tools").
   - No edit needed: `Info.plist`, the installers' names and the About window take the version from `Cargo.toml`. Never change the bundle identifier, the MSI's UpgradeCode or `MATTERLESS_START`: installed copies could no longer update.
   - Pull request into `next`; hostile review of the whole release diff; then a pull request from `next` into `main`.
   - **Merge the pull request into `main` with a merge commit, never squashed.** 0.5.0 was squashed, so git no longer saw that `main` and `next` share its changes, and 0.6.0 met 49 conflicting files. Once, for 0.6.0: `git merge -s ours origin/main` on the release branch repairs the history without changing a file (everything on `main` is in `next` already; its one fix of its own, pull request 18, is there as 2894dfb5).
   - Run the certificate test that CI leaves out because it needs the internet: `cargo test certificates_are_verified_against_the_os_store -- --ignored`.
2. **Dry run first**: Actions > release > Run workflow, branch `main` (or `next`, while the environment allows it), leave "dry_run" ticked (the default; only a run on a tag with it unticked, or a pushed tag, can publish). Approve the `release` environment when it asks. It builds, signs, notarizes and uploads the dmg as a workflow artifact (kept 14 days) but publishes nothing. Download the artifact and verify it (below). Never tag without a green dry run after a change to the build itself (`[profile.release]`, `tools/bundle-macos.sh`, a workflow): whole-program optimisation of the app needs about 4.5 GB of the runner's 7 GB, and no other CI job tries it on a Mac.
3. Tag the merge commit on `main`: `git fetch origin && git tag vX.Y.Z origin/main && git push origin vX.Y.Z`. You approve the `release` environment for the macOS job. The tag must equal `v` plus the `Cargo.toml` version and be on `main`, or the build stops.
4. The `publish` job creates a **draft** release for the tag (or fills an existing draft) with the dmg, `SHA256SUMS`, `SOURCE-OFFER.md` and the third-party source archive; the notes of a draft it creates mention the source offer (a draft you made yourself keeps your notes: add the sentence from the FFmpeg checklist). It refuses to touch an already published release.
5. The same tag starts `package-windows.yml` and `package-linux.yml`, which add their files to the draft. Wait until all three workflows are done. Read the draft (its text is a stock sentence: paste the start of the changelog section, and keep the sentence about the source offer) and check the files against the three `SHA256SUMS` files.
6. **Last, right before publishing**: run `manifest.yml` from `main` with the tag, and approve it ("The update manifest" below). It wants exactly one dmg, one msi, one AppImage and one .deb on the draft and the changelog heading of step 1. Check that `latest.json` and `latest.json.sig` are on the draft. The time of signing orders the releases: apps refuse a manifest signed before one they have already seen. So a manifest that waited in a draft while another release was signed and published is refused by everyone who has seen that other one. **If anything else was published since, run it again**; it replaces both files on the draft.
7. Press Publish, as the latest release and not as a pre-release: the app asks for `releases/latest/download/latest.json`. Nothing publishes by itself. Then press **Check for updates** in a copy of the release: it should find itself the newest. Update the status line at the top of this file.
8. **If you ever withdraw a release: at once sign a newer manifest**, for a fixed version, or again for the release that is now the newest ("The signing date is a serial" below). Until then the copies that saw the withdrawn one only get an error: a copy that has not checked since still offers it, and may have it downloaded and waiting for "Restart to update", and none of them hears of any update.

## Scripts the workflows share

`release.yml`, `package-windows.yml`, `package-linux.yml` and `manifest.yml` share the tag check, the first three also the upload, so a rule cannot hold in one and be missing in another:

- `tools/check-tag.sh` stops a build unless the tag is `v` plus the `Cargo.toml` version and its commit is on `main`.
- `tools/attach-release.sh` checks the files against their checksums, stops if the folder holds a file that the checksum file does not list, creates the draft release if it is missing, stops if the release is published, and uploads. Its job checks out the tag's own source for the script, without keeping the credentials.

`tools/test-release.sh` runs both against a scratch repository and a stand-in for `gh`, and fails when a workflow uses an action that is not pinned by its full commit SHA. `tools/check.sh` and CI run it.

## Pinned tools

What ends up in a release, or builds it, is fixed by a hash or a version in this repository, so that nobody else's update changes a release unseen:

- **Actions** by full commit SHA (`tools/test-release.sh` fails otherwise). GitHub can enforce it as well, also for actions that other actions use: Settings > Actions > General > "Require actions to be pinned to a full-length commit SHA" (off on 2026-12-25; the owner's switch, listed in "Cut a release").
- **No build cache.** Every package is compiled from the locked sources. A cache written by any run on `next` can be read by a tag's run, and it would carry compiled code into a release that nobody reviewed. It costs about 6 minutes per packaging run.
- **WiX** by version and SHA-512 (`package-windows.yml`): the package is downloaded, checked, and installed from that folder only. The hash is `packageHash` of the package's entry in NuGet's catalogue (`https://api.nuget.org/v3/registration5-gz-semver2/wix/4.0.6.json` links to it).
- **appimagetool and the AppImage runtime** by release and sha256 (`packaging/linux/build-appimage.sh`). The runtime is the small program at the start of every AppImage; without the pin appimagetool fetches the newest one, unchecked. To change it, take a dated release of `AppImage/type2-runtime` (not `continuous`) and the asset's `digest`.
- **FFmpeg and dav1d** (the AV1 decoder, which reads other people's files) by version: Homebrew can only install its newest, so `release.yml` updates Homebrew's formula list, installs, and stops before anything is built when either version is not the one in `THIRD-PARTY-FFMPEG.md`. Then update them on a Mac, try a video, run `tools/ffmpeg-notices.sh`, commit, and run again. That is why the dry run comes first. The other libraries FFmpeg uses are not compared with that file; `bundle-macos.sh` warns when they differ, and stops when one is older than Homebrew's current formula. So the install step also names those the runner image preinstalls (`openssl@4`, `xz`).
- **Not pinned:** the runner images, Homebrew and its formulae, the Rust compiler (newest stable), Ubuntu's packages.

## Windows (`.github/workflows/package-windows.yml`, spec 072 phase 1b)

It builds `matterless-<version>-windows-x86_64.msi`, the portable `.zip` (`matterless.exe`, `matterless-latex.exe`, LICENSE, THIRD-PARTY-NOTICES.md) and `SHA256SUMS-windows` (its own name, so it does not overwrite the macOS `SHA256SUMS`). It uses no secrets and has no `release` environment. On a pull request that touches `packaging/windows/**`, `latex-helper/**`, the workflow, `Cargo.toml` or `Cargo.lock`, and on a manual run, it builds, test-installs and uploads the files as a workflow artifact (14 days). On a `v*` tag it also checks the tag against `Cargo.toml` and `main`, then a separate job (the only one with `contents: write`) attaches the files to the DRAFT release, creating the draft if missing and refusing a published one. Publishing stays yours.

- The MSI is per user (HKCU, `%LOCALAPPDATA%\Programs\matterless`), the UpgradeCode in `matterless.wxs` must never change, and the MSI version is `Cargo.toml`'s version without a pre-release suffix (major and minor below 256). It registers `mattermost://` for the installing user (`HKCU\Software\Classes\mattermost`, its own component with its own fixed Guid, so the first component's Guid is unchanged); that takes the scheme from the official Mattermost client for that user, which `docs/help.md` states, and the app reads the link from argv and keeps one instance per user (`src/instance.rs`, spec 072; bead mtl-ff4v.13). `test-install.ps1` checks the key after install and upgrade and that it is gone after uninstall.
- An update removes the old version inside the new one's transaction (`MajorUpgrade Schedule="afterInstallInitialize"`), so a failed or cancelled one leaves the old version installed. `build.ps1` also makes `dist/test/matterless-failing.msi`, a newer version whose last step fails on purpose (`-d FailForTest=1`; never uploaded), and `test-install.ps1` checks that the old version is still there, complete, after it.
- Build and test by hand on Windows: `cargo build --release -p matterless -p latex-helper --locked; ./packaging/windows/build.ps1; ./packaging/windows/test-install.ps1 -Msi dist/<the msi> -NewerMsi dist/test/matterless-newer.msi -FailingMsi dist/test/matterless-failing.msi` (needs `dotnet tool install --global wix --version 4.0.6`; CI also checks its hash). The test installs and removes matterless for the current user.
- WiX is pinned to 4.0.6, the last v4 release on NuGet; later versions ask you to accept the WiX maintenance-fee licence, a decision for the owner.
- `assets/logo/app-icon.ico` is made by `tools/make-ico.py` from the PNG exports (16 to 256 px); rerun it after changing the logo.
- **Signing is off.** The files are unsigned and Windows SmartScreen will warn. The repository variable `SIGN_WINDOWS` (Settings > Secrets and variables > Actions > Variables) is the switch for later: while signing is not written, setting it to `true` makes the build fail on purpose, so nothing unsigned goes out believed signed. Where to add it is marked in the workflow (sign both exe files before `build.ps1`, the msi after, then rewrite the sums). Options are in bead mtl-ff4v.5 and spec 072.
- A green run proves: the `.wxs` compiles (warnings of the ICE validation are in the log); the File table lists the programs and notices; silent install, a failing upgrade, an upgrade and uninstall leave what `test-install.ps1` expects; the zip and sums are made. The maintainer installed and used the 0.5.0 msi. A run does not prove that the app launches, hands a `mattermost://` argument to the running instance, or looks right under SmartScreen; nobody has clicked a `mattermost://` link on Windows yet. The `WiX` `RegistryValue Value=""` for `URL Protocol` and the quoting of `"%1"` are the first things to check if links do nothing.

## Linux packages (x86_64)

`.github/workflows/package-linux.yml` builds `matterless_<version>_amd64.deb` and `matterless-<version>-x86_64.AppImage` on `ubuntu-22.04` (glibc 2.35, so that is the minimum distro; newer ones work). It runs on pull requests touching `packaging/linux/**`, `signin-helper/**`, `latex-helper/**`, `pdf-helper/**`, the workflow, `Cargo.toml` or `Cargo.lock`, by hand, and on a `v*` tag; only the tag run has a write job, which attaches both files and `SHA256SUMS-linux` to the draft release (created if missing; a published release is never touched). It needs no secret. Check with `sha256sum -c SHA256SUMS-linux`.

- Both packages carry `matterless-signin`, the single sign-on window (build with `-p matterless -p signin-helper -p latex-helper -p pdf-helper`; needs `libwebkit2gtk-4.1-dev`). The `.deb` depends on WebKitGTK through `dpkg-shlibdeps`; the AppImage bundles no libraries, so there single sign-on works only if the system has WebKitGTK 4.1.
- Every package (macOS, Windows, Linux) carries `matterless-latex` next to the app: it draws LaTeX formulas in a process of its own (`latex-helper/`). It links only the system's C library. On macOS it works only under `sandbox-exec`.
- The macOS and Linux packages carry `matterless-pdf`, which draws PDF pages. `matterless-pdf 0 9 </dev/null` answers "failed to fill whole buffer" once its sandbox holds, and "the lock-down does not hold" otherwise; that is a quick check by hand.
- `tools/check-helpers.sh <folder>` has both programs draw something in their sandbox (one formula, one page). The macOS signing script runs it, also for an ad hoc build, and the Linux workflow runs it on the installed .deb and on the AppImage. Run it on any Linux system where formulas or PDF pages do not appear, for example `tools/check-helpers.sh /usr/bin`.
- `.deb`: plain `dpkg-deb`. Depends = the libraries `dpkg-shlibdeps` finds the binaries linking, plus the ones winit and glutin open with dlopen (Wayland, X11, xkbcommon, GL/EGL; listed in `build-deb.sh`). File dialogs (rfd) go through xdg-desktop-portal, which is only Recommended, with no GTK. Recommends also a secret service (`gnome-keyring | kwalletd5 | kwalletd6 | keepassxc`): without one, saving the sign-in fails, the app shows the error and the sign-in lasts for that run only (read from `src/store.rs` and `src/drain_session.rs`, not run on Linux); `MATTERLESS_NO_KEYCHAIN=1` keeps nothing and shows no error. The maintainer scripts only refresh desktop and icon caches when those tools exist.
- AppImage: the programs, desktop file, icon and notices only; no libraries bundled (system ALSA, Wayland/X11, glibc). It needs FUSE 2; without it run `./matterless-*.AppImage --appimage-extract-and-run`. appimagetool 1.9.1 and the runtime it puts in front are downloaded from their exact release URLs and checked against a sha256 in the script. No update information is embedded: updates belong to the app's own signed updater (spec 072 phase 2).
- The desktop file registers `mattermost://` (`Exec=matterless %u`, `MimeType=x-scheme-handler/mattermost;`), which makes matterless the handler for those links and takes the scheme from the official Mattermost client when both are installed (docs/help.md says so). The app reads the link from argv and keeps one instance per user (`src/instance.rs`; the lock and port file are in `$XDG_RUNTIME_DIR/matterless`). The `.deb` postinst already runs `update-desktop-database`; an AppImage only gets the handler once a desktop-integration tool (AppImageLauncher) installs its desktop file. Not run on a desktop yet.
- The workflow runs on `ubuntu-22.04`; GitHub will retire that image, so move to the next oldest LTS runner (and raise the stated minimum) when it does.
- Not in the packages: video and sound (`video-helper` is macOS only), FFmpeg, so no source offer is attached.
- A green run proves: both scripts run, `dpkg-deb -I/-c` contents, lintian (warnings only), install, `ldd` without missing libraries, `desktop-file-validate`, removal, the AppImage extracted and checked, and the sign-in window taking a server's answer on a virtual display. It does not prove that the app starts on a desktop; nobody has tried that by hand yet.

## The update manifest (spec 072, phase 2; `.github/workflows/manifest.yml`, run by hand)

After `release.yml`, `package-windows.yml` and `package-linux.yml` have attached their files to the DRAFT release: Actions > manifest > Run workflow, tag `vX.Y.Z`. You approve the `release` environment (it holds `UPDATE_SIGNING_KEY`). It downloads the installers from the draft, takes the notes from the CHANGELOG section of that version, writes, signs and verifies `latest.json`, and attaches it with `latest.json.sig`. It stops for a published release, a tag not on `main`, a version that does not match `Cargo.toml`, or the placeholder key. The manual commands below are the same steps by hand.

The app learns about a new version from `latest.json` and `latest.json.sig`, two more files of the release. They are made after the installers exist, from the files themselves, so the sizes and sha256 are those of the published files.

One-time setup (the maintainer; Claude never holds the private key):
1. `cargo run -p update-tool -- keygen ~/.matterless-update-key` writes `update-signing.key` (private, mode 0600) and `update-signing.pub` and prints the public key. Back the private key up offline (password manager or an encrypted drive); never commit it.
2. Replace the placeholder in `src/update_key.rs` with the printed public key and commit. From the first release built with it, apps check for updates; apps built before it never do.
3. Add the secret `UPDATE_SIGNING_KEY` (the text of `update-signing.key`) to the `release` environment (done for this repository). The workflow `manifest.yml` uses it, nothing else does.

Before a release that should check for updates, make sure `src/update_key.rs` no longer holds the all-zero placeholder (a build with it ships with updates silently off; `manifest.yml` refuses the placeholder, so a release carrying it gets no manifest).

Per release: `UPDATE_SIGNING_KEY="$(cat ~/.matterless-update-key/update-signing.key)" tools/make-manifest.sh <dir with the installers> X.Y.Z <notes.md>` writes `latest.json` into the directory, signs it, and verifies the signature against the key in `src/update_key.rs`. Attach both files to the release. Installers must be named as the workflows name them: `matterless-<version>-arm64.dmg`, `matterless-<version>-windows-x86_64.msi`, `matterless-<version>-x86_64.AppImage`, `matterless_<version>_amd64.deb` (`classify` in `update-tool/src/main.rs`); other files (SHA256SUMS, source archives) are ignored. Check with `update-tool verify latest.json --pub <public key>`.

Publish the two files **with** the installers in one release, and never edit `latest.json` afterwards (any change breaks the signature: make a new one). The workflow attaches only to a draft and never publishes: you publish after both files are on it, because the app asks for `releases/latest/download/latest.json`. The workflow also needs exactly one dmg, msi, AppImage and deb on the draft (so the three installer workflows must be finished) and only runs from the `main` branch.

**The signing date is a serial.** `make-manifest.sh` writes the current time as `published_at`, and an app that has believed one manifest, also one that offered it nothing, refuses every older one (and one dated more than a day ahead of its clock). So if you withdraw a release, do not just let the previous one become the latest again: people who saw the withdrawn one would only get "older than what this copy has already seen". (That answer does take the offer, and a download waiting for the restart, off their screen at the next check, up to a day later; it offers nothing in their place.) It is urgent. Publish a fixed release with a higher version, or sign the previous release's manifest again by hand (command above) and replace both files on it. A copy that has checked since then is never offered the withdrawn release again, even if somebody serves its old files to it.

**What this does not stop:** somebody who controls a user's connection can serve the same signed manifest for ever, because it has no expiry date. That copy then never hears of a newer release; About shows the date its update information was signed.

**Risk to know**: the key lives in the `release` environment, whose branch policy also allows `next` and `v*`. The job itself only runs from `main`, but a workflow file edited on `next` could be dispatched from there with your one approval. Removing `next` from the environment's deployment branches closes that (Settings > Environments > release); the approval screen shows the branch, so read it before approving.

## Secrets (by name only)

| Name | What it is |
|---|---|
| `UPDATE_SIGNING_KEY` (in the `release` environment) | the ed25519 private key that signs `latest.json`; used only by `manifest.yml`, in a step that builds nothing |
| `MACOS_CERT_P12_BASE64` | the Developer ID Application certificate with its private key, as a .p12, base64 encoded |
| `MACOS_CERT_PASSWORD` | the password of that .p12 |
| `APPLE_TEAM_ID` | the Apple team id (the workflow picks the "Developer ID Application" identity of this team) |
| `NOTARY_KEY_P8` | the App Store Connect API key file (`AuthKey_XXXX.p8`), the whole text |
| `NOTARY_KEY_ID` | the key id of that API key |
| `NOTARY_ISSUER_ID` | the issuer id of the App Store Connect team |

Never paste any of these into an issue, a pull request, a workflow log or a chat; never commit the .p8 or .p12 (`.gitignore` and `tools/check-secrets.sh` refuse them). The workflow does not run on pull requests, so a fork never gets them. Anyone with write access could push a tag or branch carrying an edited workflow, so all seven belong in the `release` environment, where every run waits for your approval.

**As of 2026-12-26 only `UPDATE_SIGNING_KEY` is there; the six Apple ones are repository secrets**, which any workflow file on any branch can read without an approval (security audit 10, bead mtl-rp1r). The owner's steps, before the next tag:

1. Settings > Environments > `release`: add the six under the same names. GitHub does not show a stored value, so take them from the originals (the .p12, its password, the .p8, the ids). If an original is gone, make a new one at Apple.
2. Settings > Secrets and variables > Actions: delete the six repository secrets.
3. Check: `gh secret list` shows none of them, `gh secret list --env release` shows all seven.
4. A dry run of `release.yml` from `main` must sign and notarize.

The jobs already say `environment: release`, so no workflow changes. The environment asks for a reviewer and allows `main`, `next` and `v*`; no rule protects `v*` tags yet (bead mtl-2a45).

The build (cargo, which runs dependency build scripts) happens before the certificate and key are written; it runs on `v*` tags and on manual runs of `main` or `next`. If one leaks: revoke it at Apple (the API key in App Store Connect, the certificate in the developer account), make a new one, replace the secret.

## What the macOS job does

`tools/sign-macos.sh` (run it yourself with `SKIP_BUNDLE=1` after `tools/bundle-macos.sh`): signs the FFmpeg libraries, `video-helper`, `matterless-latex`, `matterless-pdf`, `matterless` and the app with `--options runtime --timestamp` (Developer ID), builds `matterless-<version>-arm64.dmg` (volume "matterless <version>", an Applications link), signs it, submits it with `notarytool --wait`, staples the ticket, then checks `codesign --verify --deep --strict`, `spctl --assess` and `stapler validate`, starts each signed helper once (to catch a refused library; `matterless-latex` and `matterless-pdf` also draw something), writes `SHA256SUMS` and copies `SOURCE-OFFER.md` next to the dmg. The dmg root holds `matterless.app`, the Applications link and a `Licenses` folder (`SOURCE-OFFER.md`, `THIRD-PARTY-NOTICES.md`, `THIRD-PARTY-FFMPEG.md`, `LICENSE`); the script mounts the dmg and fails when one is missing. In CI `REQUIRE_SIGNING=1` makes any skipped step an error. Run without credentials it ends after an ad hoc dmg and prints "DRY RUN ... NOT fit to publish".

The temporary keychain, the certificate file and the .p8 are created in `$RUNNER_TEMP` with a random keychain password and removed in a final `always()` step.

## Verify a downloaded dmg

```sh
shasum -a 256 -c SHA256SUMS                       # next to the dmg
xcrun stapler validate matterless-*.dmg
spctl --assess --type open --context context:primary-signature -vv matterless-*.dmg
hdiutil attach -nobrowse matterless-*.dmg         # then, on the mounted app:
codesign --verify --deep --strict --verbose=2 /Volumes/matterless*/matterless.app
codesign -dvv /Volumes/matterless*/matterless.app # Authority: Developer ID Application, flags=0x10000(runtime), Timestamp present
spctl --assess --type execute -vv /Volumes/matterless*/matterless.app   # source=Notarized Developer ID
```

## If a run fails

- "the signed video-helper does not start (exit 134)": library validation refused a library. Re-run with `HELPER_DISABLE_LIB_VALIDATION=1` set in the workflow step (spec 072, "Phase 1a status") and tell the maintainer.
- Notarization "Invalid": the script prints `notarytool log`; the usual causes are a binary without the hardened runtime or without a secure timestamp.
- "no Developer ID Application identity": the .p12 holds a different certificate type (an "Apple Distribution" certificate cannot sign a dmg for download) or `APPLE_TEAM_ID` is wrong.

## Known limits

Before a release, run `tools/check-helpers.sh matterless.app/Contents/MacOS` with the app from the dmg on the oldest macOS that `LSMinimumSystemVersion` in `tools/bundle-macos.sh` names (11.0): the sandbox of the helper programs was only tried on macOS 27.2 with Apple silicon (bead mtl-0mpb). If no such Mac is at hand, say so in the release notes.

The app inside the dmg is not stapled itself (only the dmg is), so its first launch after copying needs an online Gatekeeper check. The start test in the script runs `video-helper` unsandboxed; `tools/check-helpers.sh` then has it open a sound file, and `matterless-latex` and `matterless-pdf` draw something, in the sandbox as the app has them do it. The runner image (`macos-latest`) is not pinned, and Homebrew's libraries are built for the runner's macOS, so the minimum macOS for video can drift (the versions of FFmpeg and dav1d are checked, see "Pinned tools").

Apple silicon only. The FFmpeg libraries are Homebrew's.

## FFmpeg licence checklist (decision 2026-12-20: ship the GPL build with notices and a source offer)

Homebrew's FFmpeg and the libraries it needs are bundled in the app. They are GPL-3.0-or-later builds (x264, x265), so the dmg carries their notices and a written source offer (`docs/licence-audit.md`). The build writes `THIRD-PARTY-FFMPEG.md` and `SOURCE-OFFER.md` into the app from the exact Homebrew versions it bundles; the dmg has them, with `THIRD-PARTY-NOTICES.md` and `LICENSE`, in a `Licenses` folder (the script refuses a dmg without them), and the release workflow attaches `SOURCE-OFFER.md` and `matterless-<version>-third-party-sources.tar` (the source archives and the Homebrew formulae, each checked against Homebrew's sha256) to the draft. Before you publish a draft:

1. The notices match the release build. The bundle step warns "THIRD-PARTY-FFMPEG.md in the repository differs" when the runner's Homebrew versions are not the ones checked in. The dmg is right either way; to keep the About window and the repository in step, run `tools/ffmpeg-notices.sh` on a Mac with the same Homebrew versions, commit, and re-run.
2. The recorded FFmpeg build is still what you accept: in the log or in `SOURCE-OFFER.md` the configuration must show `--enable-gpl --enable-version3` and no `--enable-nonfree` (the script stops on nonfree or when `ffmpeg -L` and the flags disagree).
3. The source offer URLs still work: open the release page, the upstream links and the `Formula/...` paths in `SOURCE-OFFER.md`, and check the `.tar` is attached and complete (11 formulae, x264 as a git archive).
4. Keep the source tar for every published dmg (the offer, GPL-3.0 section 6(d)/6(b), promises it for as long as the dmg is distributed and at least three years): never delete it from a published release, and if a release is removed or recreated, re-attach the tar (download it first from the workflow run's `macos-dmg` artifact, kept 14 days, or keep your own copy of it with the release's `SHA256SUMS`). `SHA256SUMS` covers the dmg, `SOURCE-OFFER.md` and the tar; the publish job verifies all three. The tar also holds each Homebrew formula in `formulae/` (libvpx's carries a patch). This is engineering wording, not legal advice.
5. The licence decision is still the owner's: this is an engineering review, not legal advice. Bead mtl-ff4v.12 (a decoder-only LGPL FFmpeg built from source) stays open as the later way to drop the GPL weight, the encoders and the size.

## What the in-app installer relies on

Every release must keep these, or installed copies refuse it (they stay as they were): the `--self-check` argument (prints the version and exits), the app at the root of the dmg named `matterless.app`, the same bundle identifier and Developer ID team, and `matterless` as the program inside it.

- **Windows MSI:** the per-user scope, the folder `%LOCALAPPDATA%\Programs\matterless` and the property `MATTERLESS_START` (it starts the new version after an update; without it the update installs but nothing opens). A unit test compares these with `matterless.wxs`, and `test-install.ps1` upgrades with the property and has Windows report the start of `matterless.exe` (so it needs an administrator, as on the runner).
- **`.deb`:** the package name `matterless` and the program `/usr/bin/matterless`; that is how a copy knows it came from the package.

**What a later manifest may add.** 0.6.0 is the first release that reads `latest.json`, so its rules (`parse_manifest` in `update-core/src/lib.rs`) bind every later one. Installed copies skip or ignore these:

- Downloads for a new system, processor or kind of file. The copy skips an entry whose `os`, `arch` or `kind` is not, letter for letter, in its lists, and uses nothing else in it. 0.6.0 knows `macos`, `windows`, `linux`; `aarch64`, `x86_64`; `dmg`, `msi`, `appimage`, `deb`. Every entry must still name all three as text. For `update-tool` to write a new one, add it to those lists and to `classify`; until then it refuses to sign or verify such a manifest, so a misspelled name cannot slip through.
- New fields, in an entry or beside `version`. Old copies ignore them, so a field cannot hold them back: one that said "needs macOS 14" would not stop 0.6.0 from offering the file.

To keep old copies from being offered a file they cannot use (a release that needs a newer macOS, say), publish it under a new `kind` and leave out `dmg`. 0.6.0 then offers nothing and says "No newer version for this system" when asked. (`manifest.yml` insists on exactly one dmg, msi, AppImage and .deb: that check would have to change with it.)

What it may never change, or 0.6.0 refuses the whole manifest or offers nothing:

- An entry with known names has the same fields and rules as now, also when it is for another system: `url` exactly `https://github.com/tjdownes/matterless/releases/download/v<version>/<file>`, `sha256` as 64 lowercase hex digits, `size` from 1 byte to 1 GiB, and each `os`, `arch` and `kind` together only once.
- Each system keeps an entry under the names it has now, unless old copies are to be left out on purpose (above). If macOS came only as a `pkg`, or as `universal`, installed copies would never hear of the release.
- `schema` stays 1; `version` is `X.Y.Z` or `X.Y.Z-prerelease`; `published_at` has the form `YYYY-MM-DDTHH:MM:SSZ`; `release_notes` has at most 8,000 characters. There are 1 to 32 entries, skipped ones included, and the file has at most 64 KiB.
- The two files keep their names, their place on the newest release and the way they are signed.

**A new signing key** (spec 072, "Key rotation") takes one release in between, and only works while you still hold the old private key:

1. Make the new pair (`cargo run -p update-tool -- keygen <new folder>`) and put the new public key in `src/update_key.rs`. Leave the secret `UPDATE_SIGNING_KEY` as it is: this release is signed with the old key, which installed copies check with.
2. Before releasing it, check that the new private key and the value in `src/update_key.rs` are a pair: nothing else does, because this release is verified with the old key, and a wrong value would leave every copy that takes it unable to verify any later manifest. On your own computer, from the checkout to be released, sign a copy of the published manifest with the new key and verify it:

   ```sh
   d=$(mktemp -d)
   gh release download --repo tjdownes/matterless --pattern latest.json --dir "$d"
   cargo run -q -p update-tool -- sign "$d/latest.json" --key <new folder>/update-signing.key
   cargo run -q -p update-tool -- verify "$d/latest.json" --pub "$(sed -n 's/^pub const UPDATE_PUBLIC_KEY: &str = "\(.*\)";.*/\1/p' src/update_key.rs)"
   rm -r "$d"
   ```

   If `verify` fails, do not release. The private key stays where `keygen` put it: never copy it into the checkout or paste it anywhere.
3. Release it, and run `manifest.yml` with `verify_key` set to the OLD public key (by hand: `UPDATE_VERIFY_KEY=<old public key>`). Without it `tools/make-manifest.sh` checks against the new key and stops.
   (Copies that already have the new key fail the update check until the next release.)
4. Once it is published, set `UPDATE_SIGNING_KEY` to the new private key. Later releases leave `verify_key` empty.

Copies that skip the release in between can never verify a later manifest and have to be downloaded by hand, so publish the next release as late as you can.

What CI cannot show, so try it once by hand from one published release to the next: on Windows, that matterless closes before msiexec needs its files, that no "files in use" window appears, that the new version opens, and that Cancel in the progress window leaves the old version; on Ubuntu and Debian, that the package opens in the software centre and installs over the running copy.

The same for the offline copies, whose key in the real keychain no test reaches (once per release on a Mac, Windows and Linux, with a throwaway account): switch on **Keep recent messages on this computer for reading offline** and open a channel; restart without a connection, and the channel shows its copy; refuse the keychain (on a Mac **Deny**, on Linux cancel the unlocking), and the app says why and `matterless/offline` in the cache folder is empty; on Windows, which does not ask, start with `MATTERLESS_NO_KEYCHAIN=1`: the folder is empty too, but no message says so; switch it off, and the keychain's entry `offline copy key` is gone, and after the next start `matterless/offline.lock` is one byte long (its note that there is no key left to delete).
