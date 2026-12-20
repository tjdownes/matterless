# Feature Specification: macOS app bundle

**Feature Branch**: `feat/macos-bundle` (bead `mtl-c5a`)
**Status**: Implemented as a script for local use. Not notarised, not a disk image.

## User Scenarios & Testing

`tools/bundle-macos.sh` builds `target/bundle/matterless.app`: double-clickable, with the matterless icon, the bundle id `io.github.tjdownes.matterless` (the Dock and the app switcher identify the app by it; desktop notifications still come from macOS's generic sender: the notification library is not told the bundle id) and the video helper next to the program.

**Acceptance Scenarios**:
1. After the script, `open target/bundle/matterless.app` starts the app with its icon in the Dock and window.
2. The bundle contains the program, `video-helper`, `matterless.icns`, the `LICENSE` and an `Info.plist` that passes `plutil -lint`; the version is the one in `Cargo.toml`.
3. The bundle is signed ad hoc (`codesign -s -`): it runs on this Mac. Giving it to others needs a developer certificate and notarisation (out of scope).

## Requirements

- **FR-001**: The script stops on the first error (`set -eu`), builds with `--locked`, and writes only under `target/` (the build) and `target/bundle/` (the bundle).
- **FR-002**: FFmpeg is not copied in: the helper loads Homebrew's libraries (the sandbox profile allows `/opt/homebrew`), so video needs `brew install ffmpeg` on the machine that runs the bundle.
- **FR-003**: No personal data in the bundle metadata (the id derives from the public GitHub name).

- **FR-004**: Apple silicon with Homebrew in `/opt/homebrew` only (the build checks for FFmpeg first and says what to install). Keychain: the bundle has a different code identity from a `cargo run` build, so macOS may ask once to allow keychain access to the saved sign-in (choose Always Allow; it may ask again after a rebuild, since an ad-hoc signature changes with every build); declining only means signing in again.

## Out of scope

Notarisation and a developer-signed build, a `.dmg`, bundling FFmpeg (an LGPL build is planned in spec 014), universal (Intel + Apple silicon) binaries, auto-update.
