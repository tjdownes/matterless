#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# The checks CI runs, locally, so a failure costs seconds here instead of a 20-minute CI round trip:
# unused dependencies, clippy on every target with all warnings as errors (unused imports, dead code, ...) and the whole test suite, in parallel.
# Run by the pre-commit hook (only when code changed) and the pre-push hook (always); run by hand any time.
set -eu
cd -P "$(dirname "$0")/.."
# The video helper links Homebrew's FFmpeg on a Mac; CI sets the same path.
[ -d /opt/homebrew/opt/ffmpeg/lib/pkgconfig ] && export PKG_CONFIG_PATH="/opt/homebrew/opt/ffmpeg/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
tools/check-docs.sh
tools/check-deps.sh
tools/test-release.sh
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
echo "check: cargo clippy --all-targets --workspace -- -D warnings  and  cargo test --workspace  (parallel)"
(cargo clippy --all-targets --workspace -- -D warnings >"$d/clippy" 2>&1; echo $? >"$d/clippy.rc") &
(cargo test --workspace >"$d/test" 2>&1; echo $? >"$d/test.rc") &
wait
bad=0
for c in clippy test; do
  if [ "$(cat "$d/$c.rc")" != 0 ]; then echo "check: $c FAILED:" >&2; tail -40 "$d/$c" >&2; bad=1; fi
done
[ "$bad" -eq 0 ] || { echo "check: fix the above before committing or pushing (--no-verify skips this; CI will not)." >&2; exit 1; }
grep -h "^test result" "$d/test" | head -3
echo "check: ok"
