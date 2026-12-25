#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Finds what a merge resolved with "keep both sides" leaves in the documents (Ponytail audits 5 to 8 each found it by hand). Fails on:
#   - conflict markers in any tracked text file
#   - in README, help, decisions, the changelog's Unreleased part and the parity matrices: a long line twice; in one table two rows with the
#     same first cell; under one heading two list items with the same **label**, or the same first 40 characters when there is no label
#     (not in the changelog, where several entries may share a label)
#   - a parity matrix whose total is not the count of its rows, or is there twice (the message prints the right line)
#   - a phrase from GONE
# Run by tools/check.sh, the pre-commit hook (docs-only commits too) and CI. Takes a fraction of a second.
set -eu
cd -P "$(dirname "$0")/.."

# Claims about README and help that merges keep bringing back although the feature is built. Keep this short: only what really came back once.
GONE='not supported yet.*(multiple servers|tray icon|start at login)|live notifications from (them|a server you are not on)|channel roles, converting group messages'

bad=0
hits=$(git grep -nIE '^((<<<<<<<|>>>>>>>|\|\|\|\|\|\|\|) |=======$)' || true)
if [ -n "$hits" ]; then echo "check-docs: conflict markers:" >&2; printf '%s\n' "$hits" >&2; bad=1; fi
hits=$(grep -niE "$GONE" README.md docs/help.md | cut -c1-200 || true)
if [ -n "$hits" ]; then echo "check-docs: this is built, the text says it is not (GONE in $0):" >&2; printf '%s\n' "$hits" >&2; bad=1; fi

LC_ALL=C awk '
function say(what) { printf "check-docs: %s:%d: %s\n", FILENAME, FNR, what; bad = 1 }
function once(kind, key) { if ((kind, key) in seen) say(kind " as line " seen[kind, key] ": " substr(key, 1, 80)); else seen[kind, key] = FNR }
function total(  scope, line) {   # of the matrix just read
  if (file !~ /parity-matrix/) return
  scope = n["have"] + n["partial"] + n["missing"]
  line = sprintf("**Total: %d have, %d partial, %d missing, %d out. Score %.1f%% of the %d rows in scope.**", n["have"], n["partial"], n["missing"], n["out"], scope ? 100 * (n["have"] + n["partial"] / 2) / scope : 0, scope)
  if (totals != 1 || written != line) { printf "check-docs: %s must have one total, this line:\n%s\n", file, line; bad = 1 }
}
FNR == 1 { total(); split("", seen); split("", n); file = FILENAME; totals = part = section = skip = 0; written = "" }
{ sub(/\r$/, "") }
FILENAME ~ /CHANGELOG/ && /^## / { skip = !/Unreleased/ }
skip { next }
/^\*\*(Total|Overall)|^\| \*\*Total/ { totals++; written = $0 }
/^#/ { section++ }
/^\|/ {
  if (!table) { table = 1; part++; status = 0 }
  row = $0; gsub(/\\\|/, "/", row); cells = split(row, cell, "|")
  for (i in cell) gsub(/^ +| +$/, "", cell[i])
  if (cell[2] != "") once("same first cell in table " part, cell[2])
  if (!status) { for (i = 2; i < cells; i++) if (cell[i] ~ /^Status/) status = i; if (!status) status = -1; next }
  if (status < 0 || cell[status] ~ /^-+$/) next
  word = cell[status]; sub(/[^a-z].*/, "", word); if (word == "built" || word == "done") word = "have"
  if (FILENAME ~ /parity-matrix/ && word !~ /^(have|partial|missing|out)$/) say("a status must begin with have, partial, missing or out: " cell[status])
  n[word]++; next
}
{ table = 0 }
/^- / && FILENAME !~ /CHANGELOG/ { key = substr($0, 1, 40); if (match($0, /^- \*\*[^*]+\*\*/)) key = substr($0, 1, RLENGTH); once("same start in section " section, key) }
length($0) > 60 { once("same line", $0) }
END { total(); exit bad }
' README.md docs/help.md docs/decisions.md CHANGELOG.md specs/*/parity-matrix.md >&2 || bad=1

[ "$bad" -eq 0 ] || { echo "check-docs: keep one of each, with everything that is true in it." >&2; exit 1; }
