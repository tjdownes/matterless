#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Lint the whole workspace the way CI does: clippy on every target with all warnings as errors (unused imports, dead code, ...).
# Run from the pre-push hook (.beads/hooks/pre-push); run by hand any time.
set -eu
cd -P "$(dirname "$0")/.."
# The video helper links Homebrew's FFmpeg on a Mac; CI sets the same path.
[ -d /opt/homebrew/opt/ffmpeg/lib/pkgconfig ] && export PKG_CONFIG_PATH="/opt/homebrew/opt/ffmpeg/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
echo "lint: cargo clippy --all-targets --workspace -- -D warnings"
cargo clippy --all-targets --workspace -- -D warnings || { echo "lint: fix the warnings above before pushing (git push --no-verify skips this check)." >&2; exit 1; }
