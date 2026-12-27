#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Attaches the files of a folder to the DRAFT release of the tag in $TAG, for the release workflows (docs/releasing.md). Never publishes, and
# never touches a published release.   tools/attach-release.sh <folder> <checksum file in it> <notes for a draft it creates>
# Needs gh with GH_TOKEN and GH_REPO.
set -eu
dir=$1 sums=$2 notes=$3
printf '%s' "$TAG" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$' || { echo "unexpected tag name" >&2; exit 1; }
(cd "$dir" && sha256sum -c "$sums")
# all of the folder is uploaded: a file without a checksum in the list has no business there
for f in "$dir"/*; do
  f=${f##*/}
  case $f in *"
"*) echo "a file name with a line break" >&2; exit 1 ;; esac # (grep would take each line for a name)
  [ "$f" = "$sums" ] || sed -nE 's/^[0-9a-f]{64} [ *]//p' "$dir/$sums" | grep -Fxq -e "$f" || { echo "not in $sums: $f" >&2; exit 1; }
done
# another release workflow may create the draft at the same moment: create, and accept that it exists
gh release view "$TAG" > /dev/null 2>&1 || gh release create "$TAG" --draft --verify-tag --title "matterless ${TAG#v}" --notes "$notes" || gh release view "$TAG" > /dev/null
[ "$(gh release view "$TAG" --json isDraft --jq .isDraft)" = true ] || { echo "release $TAG is already published: not touching it" >&2; exit 1; }
gh release upload "$TAG" "$dir"/* --clobber
