#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Fails on a dependency in a Cargo.toml of the workspace that the crate's own sources never name (`name::...`, `use name`).
# Run by tools/check.sh and CI.
# shortcut: a text search, not a compiler: a name left only in a comment, or a module of the same name, counts as used. If that ever hides
# something, use cargo-machete or cargo-udeps.
set -eu
cd -P "$(dirname "$0")/.."

# Dependencies that are there for their features only, one "Cargo.toml dependency" a line; the reason belongs next to them in the Cargo.toml.
ALLOW=''

bad=0
for toml in $(git ls-files Cargo.toml '*/Cargo.toml' ':!vendor'); do
  dir=$(dirname "$toml")
  used=$(git grep -hoE '[A-Za-z0-9_]+::|(use|extern crate) [a-z0-9_]+' -- "$dir/src" "$dir/tests" "$dir/build.rs" | sed 's/::$//; s/.* //' | sort -u)
  for dep in $(awk '/^\[/ { on = /dependencies\]$/ } on && /^[A-Za-z0-9_-]+ *[=.]/ { sub(/[ =.].*/, ""); print }' "$toml" | sort -u); do
    if printf '%s\n' "$used" | grep -qx "$(printf '%s' "$dep" | tr - _)" || printf '%s\n' "$ALLOW" | grep -qx "$toml $dep"; then continue; fi
    echo "check-deps: $toml: nothing in $dir uses $dep (remove it, or list it in ALLOW in $0)" >&2; bad=1
  done
done
exit "$bad"
