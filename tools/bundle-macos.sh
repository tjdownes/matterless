#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Build matterless as a macOS app bundle: target/bundle/matterless.app (own icon, bundle id, notification identity).
# Needs: Apple silicon with Homebrew in /opt/homebrew, Rust, FFmpeg for the video helper (brew install ffmpeg), and the macOS tools
# plutil/codesign. (The video sandbox profile only allows /opt/homebrew, so an Intel Mac would build but could not play video.)
# The FFmpeg libraries the video helper needs (with everything they link from /opt/homebrew) are copied into Contents/Frameworks and
# relinked to @rpath, so the app runs on a Mac without Homebrew. The bundle is signed ad hoc ("-"): good for running on this Mac, not
# for handing to others (tools/sign-macos.sh does the Developer ID signing, the dmg and notarisation). The libraries are GPL-3.0-or-later
# builds: their notices and the source offer go into Contents/Resources (tools/ffmpeg-notices.sh, docs/licence-audit.md).
set -euo pipefail

cd -P "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP=target/bundle/matterless.app

export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-/opt/homebrew/opt/ffmpeg/lib/pkgconfig}"
pkg-config --exists libavformat || { echo "FFmpeg not found: run  brew install ffmpeg  first" >&2; exit 1; }
# Keep the build user's home folder (sources, the cargo registry) out of the binary's panic and debug strings.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~"
# The app by itself: optimising it as a whole takes about 4.5 GB, and a release runner has 7.
cargo build --release --locked -p matterless
cargo build --release --locked -p video-helper -p latex-helper -p pdf-helper

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/matterless "$APP/Contents/MacOS/matterless"
cp target/release/video-helper "$APP/Contents/MacOS/video-helper" # the app looks for it next to itself
cp target/release/matterless-latex "$APP/Contents/MacOS/matterless-latex" # draws formulas; also next to the app
cp target/release/matterless-pdf "$APP/Contents/MacOS/matterless-pdf" # draws PDF pages; also next to the app
cp assets/logo/app-icon.icns "$APP/Contents/Resources/matterless.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"
cp THIRD-PARTY-NOTICES.md "$APP/Contents/Resources/THIRD-PARTY-NOTICES.md"
# Notices and the written source offer for the Homebrew libraries copied below, generated from the exact ones this build links (GPL-3.0 section 6).
tools/ffmpeg-notices.sh "$APP/Contents/Resources"
for f in THIRD-PARTY-FFMPEG.md SOURCE-OFFER.md; do
  cmp -s "$f" "$APP/Contents/Resources/$f" || {
    echo "WARNING: $f in the repository differs from this build's Homebrew versions: run tools/ffmpeg-notices.sh and commit it (the app's About window shows the checked-in copy)" >&2
    diff "$f" "$APP/Contents/Resources/$f" | head -60 >&2 || true # what differs, so the log says which versions to match
  }
done

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>matterless</string>
  <key>CFBundleDisplayName</key><string>matterless</string>
  <key>CFBundleIdentifier</key><string>io.github.tjdownes.matterless</string>
  <key>CFBundleExecutable</key><string>matterless</string>
  <key>CFBundleIconFile</key><string>matterless</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright (C) 2026 TJ Downes. GPL-3.0-or-later.</string>
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>Mattermost link</string>
    <key>CFBundleURLSchemes</key><array><string>mattermost</string></array>
  </dict></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
</dict>
</plist>
PLIST

plutil -lint "$APP/Contents/Info.plist"

# Copy every /opt/homebrew library `$1` links (and theirs, recursively) next to the app and point `$1` at the copy.
FW="$APP/Contents/Frameworks"
bundle_libs() {
  otool -L "$1" | tail -n +2 | awk '{print $1}' | while read -r dep; do
    case "$dep" in /opt/homebrew/*) ;; *) continue ;; esac
    name=${dep##*/}
    if [ ! -f "$FW/$name" ]; then
      cp -L "$dep" "$FW/$name" # not `cp && chmod`: `set -e` ignores a failure on the left of &&
      chmod u+w "$FW/$name"
      install_name_tool -id "@rpath/$name" "$FW/$name"
      bundle_libs "$FW/$name"
    fi
    install_name_tool -change "$dep" "@rpath/$name" "$1"
  done
}
mkdir -p "$FW"
bundle_libs "$APP/Contents/MacOS/video-helper"
install_name_tool -add_rpath @executable_path/../Frameworks "$APP/Contents/MacOS/video-helper"
links=$(otool -L "$APP/Contents/MacOS/"* "$FW"/*) # not `if otool | grep -q`: a failing otool would count as "none found"
case "$links" in */opt/homebrew/*) echo "a library still points into /opt/homebrew" >&2; exit 1 ;; esac
for f in "$FW"/*; do codesign --force --sign - "$f"; done
for f in video-helper matterless-latex matterless-pdf; do codesign --force --sign - "$APP/Contents/MacOS/$f"; done
codesign --force --sign - "$APP"
echo "Built $APP (version $VERSION). Open it with: open $APP"
