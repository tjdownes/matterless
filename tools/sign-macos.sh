#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Build the macOS release: target/release-macos/matterless-<version>-arm64.dmg and SHA256SUMS (spec 072, phase 1a).
#   1. tools/bundle-macos.sh builds the app with the FFmpeg libraries inside it (ad hoc signed). SKIP_BUNDLE=1 reuses target/bundle.
#   2. If the Developer ID identity is in the keychain search list, the app is re-signed with the hardened runtime and a secure
#      timestamp: the FFmpeg libraries first, then video-helper, matterless-latex and matterless-pdf, then matterless, then the app (never only `--deep`).
#   3. A .dmg (volume "matterless <version>", an /Applications link, and a Licenses folder with the source offer and notices, checked) is made and, when signed, signed too.
#   4. If NOTARY_KEY_PATH (a .p8 file), NOTARY_KEY_ID and NOTARY_ISSUER_ID are set, the dmg is notarized with notarytool and stapled.
#   5. Everything is verified (codesign, spctl, stapler) and a smoke test starts the signed helpers (library validation).
# Without the identity or the notary variables it still finishes, with an ad hoc dmg, and says what it skipped.
# REQUIRE_SIGNING=1 (CI) turns every skip into an error, so a release can never be quietly ad hoc.
# Variables: SIGN_IDENTITY (default below), NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID, REQUIRE_SIGNING, SKIP_BUNDLE,
# HELPER_DISABLE_LIB_VALIDATION=1 (fallback, see docs/releasing.md). Secrets are never printed; there is no `set -x`.
set -eu

cd -P "$(dirname "$0")/.."
IDENTITY=${SIGN_IDENTITY:-Developer ID Application: Trampas Downes (285R2N9DL7)}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT=target/release-macos
DMG=$OUT/matterless-$VERSION-arm64.dmg
skipped=""

TMP=$(mktemp -d "${TMPDIR:-/tmp}/matterless-sign.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
trap 'exit 1' INT TERM

skip() { # skip <what>: fatal when signing is required
  if [ "${REQUIRE_SIGNING:-}" = 1 ]; then echo "REQUIRE_SIGNING is set but: $1" >&2; exit 1; fi
  skipped="$skipped
  - $1"
}

[ "${SKIP_BUNDLE:-}" = 1 ] || tools/bundle-macos.sh
mkdir -p "$OUT"
ditto target/bundle/matterless.app "$TMP/matterless.app"
APP=$TMP/matterless.app

signed=0
if security find-identity -v -p codesigning | grep -qF "\"$IDENTITY\""; then
  signed=1
  sign() { codesign --force --options runtime --timestamp --sign "$IDENTITY" "$@"; }
  for f in "$APP"/Contents/Frameworks/*.dylib; do sign "$f"; done
  if [ "${HELPER_DISABLE_LIB_VALIDATION:-}" = 1 ]; then
    printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>com.apple.security.cs.disable-library-validation</key><true/></dict></plist>' > "$TMP/helper.entitlements"
    sign --entitlements "$TMP/helper.entitlements" "$APP/Contents/MacOS/video-helper"
  else
    sign "$APP/Contents/MacOS/video-helper"
  fi
  sign "$APP/Contents/MacOS/matterless-latex"
  sign "$APP/Contents/MacOS/matterless-pdf"
  sign "$APP/Contents/MacOS/matterless"
  sign "$APP"
  codesign --verify --deep --strict --verbose=2 "$APP"
  # Library validation: the hardened helper only loads libraries from the same team. Exit 2 means it reached main(); a dyld refusal aborts (134).
  rc=0; "$APP/Contents/MacOS/video-helper" >/dev/null 2>&1 || rc=$?
  [ "$rc" = 2 ] || { echo "the signed video-helper does not start (exit $rc): a library was refused" >&2; exit 1; }
else
  skip "no code signing identity \"$IDENTITY\" in the keychain: the app stays ad hoc signed (set SIGN_IDENTITY)"
fi
# These two, as the app starts them: in the sandbox, which they check before they read anything (also when only signed ad hoc).
MACOS=$(cd -P "$APP/Contents/MacOS" && pwd)
sandboxed() { p=$MACOS/$1; shift; /usr/bin/sandbox-exec -D "HELPER=$p" -f src/helper.sb "$p" "$@" </dev/null; }
# Without input the first says it is ready (4 zero bytes) and ends; the second gets as far as reading its file.
[ "$(sandboxed matterless-latex | wc -c | tr -d ' ')" = 4 ] || { echo "matterless-latex does not start in its sandbox" >&2; exit 1; }
sandboxed matterless-pdf 0 9 | grep -aq "failed to fill whole buffer" || { echo "matterless-pdf does not start in its sandbox" >&2; exit 1; }

mkdir "$TMP/dmg" "$TMP/dmg/Licenses"
# The licences and the written source offer sit next to the app in the dmg (GPL-3.0 section 6); the release page gets SOURCE-OFFER.md too.
for f in SOURCE-OFFER.md THIRD-PARTY-NOTICES.md THIRD-PARTY-FFMPEG.md LICENSE; do cp "$APP/Contents/Resources/$f" "$TMP/dmg/Licenses/$f"; done
cp "$APP/Contents/Resources/SOURCE-OFFER.md" "$OUT/SOURCE-OFFER.md"
mv "$APP" "$TMP/dmg/matterless.app"
ln -s /Applications "$TMP/dmg/Applications"
rm -f "$DMG"
# Every step says what failed: a bare `exit 1` cost a whole release run. detach is retried: "resource busy" right after a read is common on CI runners.
step() { echo "sign-macos.sh: $1" >&2; }
step "creating the dmg"
hdiutil create -volname "matterless $VERSION" -srcfolder "$TMP/dmg" -ov -format UDZO "$DMG" || { echo "hdiutil create failed" >&2; exit 1; }
if [ "$signed" = 1 ]; then step "signing the dmg"; codesign --force --timestamp --sign "$IDENTITY" "$DMG" || { echo "codesign of the dmg failed" >&2; exit 1; }; fi
# The dmg must carry the licence files (mounted read-only under $TMP, then detached).
mkdir "$TMP/mnt"
step "checking the licence files inside the dmg"
hdiutil attach -nobrowse -readonly -mountpoint "$TMP/mnt" "$DMG" > /dev/null || { echo "hdiutil attach failed" >&2; exit 1; }
missing=""
for f in SOURCE-OFFER.md THIRD-PARTY-NOTICES.md THIRD-PARTY-FFMPEG.md LICENSE; do [ -s "$TMP/mnt/Licenses/$f" ] || missing="$missing $f"; done
hdiutil detach "$TMP/mnt" > /dev/null || { sleep 3; hdiutil detach -force "$TMP/mnt" > /dev/null; } || { echo "hdiutil detach failed" >&2; exit 1; }
[ -z "$missing" ] || { echo "the dmg lacks Licenses/:$missing" >&2; exit 1; }

if [ "$signed" = 1 ] && [ -n "${NOTARY_KEY_PATH:-}" ] && [ -n "${NOTARY_KEY_ID:-}" ] && [ -n "${NOTARY_ISSUER_ID:-}" ]; then
  [ -f "$NOTARY_KEY_PATH" ] || { echo "NOTARY_KEY_PATH is not a file" >&2; exit 1; }
  rc=0
  xcrun notarytool submit "$DMG" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID" --wait > "$TMP/notary.txt" 2>&1 || rc=$?
  cat "$TMP/notary.txt"
  if [ "$rc" != 0 ] || ! grep -q 'status: Accepted' "$TMP/notary.txt"; then
    id=$(awk '/^ *id:/ {print $2; exit}' "$TMP/notary.txt")
    [ -z "$id" ] || xcrun notarytool log "$id" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID" || true
    echo "notarization was not accepted" >&2
    exit 1
  fi
  xcrun stapler staple "$DMG"
  xcrun stapler validate "$DMG"
  spctl --assess --type open --context context:primary-signature -vv "$DMG"
  spctl --assess --type execute -vv "$TMP/dmg/matterless.app" # online lookup: the ticket is on the dmg, the app inside is covered by it
else
  skip "notarization: needs a signed app and NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID"
fi

# SHA256SUMS covers the dmg, the source offer and (made by the release workflow) the source tarball of the bundled libraries.
set -- "$(basename "$DMG")" SOURCE-OFFER.md
for f in "$OUT"/matterless-*-third-party-sources.tar; do [ -f "$f" ] && set -- "$@" "$(basename "$f")"; done
[ "$#" -gt 2 ] || skip "the source tarball of the bundled libraries is missing (tools/ffmpeg-notices.sh --fetch-sources)"
(cd "$OUT" && shasum -a 256 "$@" > SHA256SUMS)
echo "Built $DMG ($(du -h "$DMG" | awk '{print $1}')); checksum in $OUT/SHA256SUMS"
[ -z "$skipped" ] || printf 'DRY RUN: this dmg is NOT fit to publish. Skipped:%s\n' "$skipped"
