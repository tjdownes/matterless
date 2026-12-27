#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
# Dependency checks: known vulnerabilities (cargo audit) and licences, bans, sources and advisories by policy (cargo deny, see deny.toml).
# Needs `cargo install cargo-audit cargo-deny` (they fetch the public advisory database).
set -eu
cd "$(dirname "$0")/.."
# The 4 known "unmaintained" notices (no fix exists) and one flaw without a fixed 5.x are accepted in deny.toml; the same ones are ignored
# here so a new one fails.
cargo audit --deny warnings \
  --ignore RUSTSEC-2026-0192 --ignore RUSTSEC-2026-0371 --ignore RUSTSEC-2026-0370 --ignore RUSTSEC-2026-0372 \
  --ignore RUSTSEC-2026-0724 # zbus 5.19 has no patched 5.x (deny.toml says who needs it); deny.toml bans an unpatched 6.x
cargo deny --workspace check
# The shipped third-party notices must match Cargo.lock on every platform (crates of the other platforms have to be fetched first).
cargo fetch --locked --quiet
tools/third-party-notices.sh
git diff --exit-code --stat -- THIRD-PARTY-NOTICES.md docs/licence-audit.md || { echo "the notices are stale: commit the regenerated files" >&2; exit 1; }
