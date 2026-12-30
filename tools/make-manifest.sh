#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Writes latest.json and latest.json.sig for a release (spec 072, phase 2; see docs/releasing.md).
#   tools/make-manifest.sh <assets-dir> <version> <notes-file>
# <assets-dir> holds the release files (matterless-<version>-arm64.dmg, ...); <notes-file> is the release notes (Markdown).
# The private key comes from the environment variable UPDATE_SIGNING_KEY (the text of update-signing.key; never a file in the repository).
# Without it the manifest is written unsigned and the script says so (REQUIRE_SIGNING=1 makes that an error, as in CI).
# The signature is then checked against the public key compiled into the app (src/update_key.rs): a mismatch fails.
# For the one release that carries a new key, UPDATE_VERIFY_KEY is the old public key, the one installed copies check with.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 <assets-dir> <version> <notes-file>" >&2; exit 2; }
dir=$1 version=$2 notes=$3
cd -P "$(dirname "$0")/.."
[ "${SKIP_BUILD:-0}" = 1 ] || cargo build --release -q -p update-tool # CI builds first, in a step that has no secret
tool=target/release/update-tool
"$tool" manifest "$dir" --version "$version" --notes "$notes" --published-at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --out "$dir/latest.json"
if [ -z "${UPDATE_SIGNING_KEY:-}" ]; then
  [ "${REQUIRE_SIGNING:-0}" = 1 ] && { echo "make-manifest: UPDATE_SIGNING_KEY is not set" >&2; exit 1; }
  echo "make-manifest: UPDATE_SIGNING_KEY not set: latest.json is NOT signed and must not be published" >&2
  exit 0
fi
printf '%s\n' "$UPDATE_SIGNING_KEY" | "$tool" sign "$dir/latest.json" --key -
pub=${UPDATE_VERIFY_KEY:-$(sed -n 's/^pub const UPDATE_PUBLIC_KEY: &str = "\(.*\)";.*/\1/p' src/update_key.rs)}
"$tool" verify "$dir/latest.json" --pub "$pub"
