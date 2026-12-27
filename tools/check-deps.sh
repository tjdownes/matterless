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

# The dependency names of a Cargo.toml: `name = ...` below a `[...dependencies]` header, and `[...dependencies.name]` headers.
names() {
  awk '{ sub(/\r$/, "") }
    /^[ \t]*\[/ { sub(/[ \t]*(#.*)?$/, ""); on = /dependencies\]$/
      if (match($0, /dependencies\.[^.]+\]$/)) print substr($0, RSTART + 13, RLENGTH - 14); next }
    on && /^[A-Za-z0-9_-]+ *[=.]/ { sub(/[ =.].*/, ""); print }' "$1" | sort -u
}

bad=0 seen=0
for toml in $(git ls-files -co --exclude-standard Cargo.toml '*/Cargo.toml' ':!vendor'); do
  dir=$(dirname "$toml")
  # files of another crate that this one takes in with `#[path = "..."]`
  shared=$(git grep --untracked -oE '#\[path = "[^"]+"' -- "$dir/src" | sed 's|[^/]*:#\[path = "||; s|"$||')
  used=$(git grep --untracked -hoE '[A-Za-z0-9_]+::|(use|extern crate) [a-z0-9_]+' -- "$dir/src" "$dir/tests" "$dir/build.rs" $shared | sed 's/::$//; s/.* //' | sort -u)
  for dep in $(names "$toml"); do
    seen=$((seen + 1))
    if printf '%s\n' "$used" | grep -qx "$(printf '%s' "$dep" | tr - _)" || printf '%s\n' "$ALLOW" | grep -qx "$toml $dep"; then continue; fi
    echo "check-deps: $toml: nothing in $dir uses $dep (remove it, or list it in ALLOW in $0)" >&2; bad=1
  done
done
[ "$seen" -gt 0 ] || { echo "check-deps: no dependencies found: the script no longer understands the Cargo.toml files" >&2; exit 1; }
exit "$bad"
