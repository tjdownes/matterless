#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Fails unless the release tag in $TAG is `v` plus the version in Cargo.toml and the checked-out commit is on main. Used by every release
# workflow (docs/releasing.md); needs a checkout of that tag with main's history (`fetch-depth: 0`).
set -eu
cd -P "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ "$TAG" = "v$version" ] || { echo "tag $TAG does not match Cargo.toml version $version" >&2; exit 1; }
git merge-base --is-ancestor HEAD origin/main || { echo "tag $TAG is not on main" >&2; exit 1; }
