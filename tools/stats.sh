#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
# Prints the project statistics of the README as a markdown table. Run from anywhere: tools/stats.sh [--no-build]
# It runs the tests and a release build (a few minutes) unless --no-build; needs FFmpeg for the video helper (see README).
set -euo pipefail
cd "$(dirname "$0")/.."
export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-/opt/homebrew/opt/ffmpeg/lib/pkgconfig}"
src() { find src video-helper/src pdf-helper/src latex-helper/src url-handler/src taskbar-badge/src spell-win/src signin-helper/src update-core/src update-tool/src -name '*.rs'; }
loc=$(src | xargs cat | wc -l | tr -d ' ')
files=$(src | wc -l | tr -d ' ')
commits=$(git rev-list --count HEAD)
specs=$(find specs -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')
shots=$(find docs/screenshots -name '*.png' | wc -l | tr -d ' ')
deps=$(grep -c '^name = ' Cargo.lock)
if [ "${1:-}" = "--no-build" ]; then tests="n/a"; size="n/a"; else
  tests=$(cargo test --workspace 2>&1 | awk '/^test result:/ {n+=$4} END {print n}')
  cargo build --release -q
  size=$(du -h target/release/matterless | cut -f1 | tr -d " ")
fi
echo "| What | Value |"
echo "|---|---|"
echo "| Lines of Rust (all crates of the project) | $loc in $files files |"
echo "| Unit tests (\`cargo test --workspace\`) | $tests |"
echo "| Commits | $commits |"
echo "| Feature specs (\`specs/\`) | $specs |"
echo "| Crates in \`Cargo.lock\` (including the project's own) | $deps |"
echo "| Release binary (\`target/release/matterless\`) | $size |"
[ -d target/bundle/matterless.app ] && echo "| macOS bundle (\`tools/bundle-macos.sh\`) | $(du -sh target/bundle/matterless.app | cut -f1 | tr -d " ") |"
echo "| Screenshots (\`docs/screenshots/\`) | $shots |"
echo "_Measured $(date +%F) at commit $(git rev-parse --short HEAD)._"
