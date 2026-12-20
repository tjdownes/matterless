#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
# Renders the demo scenes (docs/dev-screenshots.md) into docs/screenshots/. The window flashes on screen for a few seconds per picture.
set -eu
cd "$(dirname "$0")/.."
out="$PWD/docs/screenshots"
mkdir -p "$out"
cargo build --quiet
if command -v timeout >/dev/null; then limit() { timeout 30 "$@"; }
elif command -v gtimeout >/dev/null; then limit() { gtimeout 30 "$@"; }
elif command -v perl >/dev/null; then limit() { perl -e 'alarm 30; exec @ARGV' -- "$@"; }
else echo "tools/screenshots.sh needs timeout, gtimeout (brew install coreutils) or perl" >&2; exit 1; fi
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
for theme in dark light; do
  for scene in ${SCENES:-main rich rich2 rich3 settings saved admin thread switcher picker splash login dm dm2 about confirm archive create browse details card myprofile status notif search files threads jointeam link}; do
    HOME="$scratch" MATTERLESS_NO_KEYCHAIN=1 MATTERLESS_THEME=$theme MATTERLESS_SCREENSHOT_SCENE=$scene \
      MATTERLESS_SCREENSHOT="$out/$scene-$theme.png" MATTERLESS_SCREENSHOT_SCALE=1 limit ./target/debug/matterless
  done
done
# Keep the repository small: 256-colour PNGs (needs python3 with Pillow; skipped without it).
python3 - "$out" <<'PY' || echo "Pillow not found: pictures left at full size"
import sys, glob
from PIL import Image
for f in glob.glob(sys.argv[1] + "/*.png"):
    Image.open(f).convert("RGB").quantize(256, dither=Image.Dither.FLOYDSTEINBERG).save(f, optimize=True)
PY
