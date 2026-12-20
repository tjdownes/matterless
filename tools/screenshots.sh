#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
# Renders the demo scenes (docs/dev-screenshots.md) into docs/screenshots/. The window flashes on screen for a few seconds per picture.
set -eu
cd "$(dirname "$0")/.."
out="$PWD/docs/screenshots"
mkdir -p "$out"
cargo build --quiet
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
for theme in dark light; do
  for scene in main rich rich2 rich3 settings saved admin thread switcher picker splash login; do
    HOME="$scratch" MATTERLESS_NO_KEYCHAIN=1 MATTERLESS_THEME=$theme MATTERLESS_SCREENSHOT_SCENE=$scene \
      MATTERLESS_SCREENSHOT="$out/$scene-$theme.png" MATTERLESS_SCREENSHOT_SCALE=1 timeout 30 ./target/debug/matterless
  done
done
# Keep the repository small: 256-colour PNGs (needs python3 with Pillow; skipped without it).
python3 - "$out" <<'PY' || echo "Pillow not found: pictures left at full size"
import sys, glob
from PIL import Image
for f in glob.glob(sys.argv[1] + "/*.png"):
    Image.open(f).convert("RGB").quantize(256, dither=Image.Dither.FLOYDSTEINBERG).save(f, optimize=True)
PY
