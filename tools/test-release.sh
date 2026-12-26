#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Tests check-tag.sh and attach-release.sh in a scratch folder, with a stand-in for gh (nothing reaches GitHub), and that every action in
# the workflows is pinned by a full commit SHA. Run by tools/check.sh and CI; takes a second.
set -eu
cd -P "$(dirname "$0")/.."
if grep -nE '^[^#]*uses:' .github/workflows/*.yml | grep -vE 'uses: +[^ @]+@[0-9a-f]{40}( |$)'; then echo "test-release: pin this action by its full commit SHA" >&2; exit 1; fi
tools=$PWD/tools
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
fail() { echo "test-release: $1" >&2; exit 1; }

# ---- check-tag.sh: a repository with a commit on main and one that is not
# (a hook exports GIT_DIR and friends, which would point git at the real repository)
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR
r=$d/repo; mkdir -p "$r/tools"; cp "$tools/check-tag.sh" "$r/tools/"
printf '[package]\nversion = "1.2.3"\n' > "$r/Cargo.toml"
g() { git -C "$r" -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"; }
g init -q; g add -A; g commit -qm one; g update-ref refs/remotes/origin/main HEAD
tag() { TAG=$1 "$r/tools/check-tag.sh" 2> /dev/null; }
tag v1.2.3 || fail "the right tag was refused"
for t in 1.2.3 v1.2.4 v1.2.3-rc.1 "v1.2.3 " ""; do if tag "$t"; then fail "tag '$t' was accepted"; fi; done
g commit -q --allow-empty -m two
if tag v1.2.3; then fail "a commit that is not on main was accepted"; fi

# ---- attach-release.sh: gh answers from $STATE (none, draft or published) and writes down what it was asked to change
mkdir "$d/bin" "$d/files"
cat > "$d/bin/gh" <<'GH'
#!/bin/sh
s=$(cat "$STATE")
case "$2" in
  view) [ "$s" != none ] || exit 1; case "$*" in *isDraft*) if [ "$s" = draft ]; then echo true; else echo false; fi ;; esac ;;
  create) case " $* " in *" --draft --verify-tag "*) ;; *) exit 9 ;; esac; echo create >> "$STATE.log"; echo draft > "$STATE" ;;
  upload) shift 2; echo "upload $*" >> "$STATE.log" ;;
  *) exit 9 ;;
esac
GH
chmod +x "$d/bin/gh"
echo app > "$d/files/a.msi"; (cd "$d/files" && sha256sum a.msi > SUMS)
export STATE="$d/state"
attach() { : > "$STATE.log"; echo "$1" > "$STATE"; TAG=$2 PATH="$d/bin:$PATH" "$tools/attach-release.sh" "$d/files" SUMS "notes" > /dev/null 2>&1; }
did() { [ "$(cat "$STATE.log")" = "$1" ] || fail "$2: $(cat "$STATE.log")"; }
up="upload v1.2.3 $d/files/SUMS $d/files/a.msi --clobber"
attach none v1.2.3 || fail "no draft was made"
did "create
$up" "a missing draft"
attach draft v1.2.3 || fail "an existing draft was refused"
did "$up" "an existing draft"
for bad in "published v1.2.3" "draft main" "none v1.2.3;x"; do
  if attach "${bad% *}" "${bad#* }"; then fail "accepted: $bad"; fi
  did "" "$bad"
done
for stray in b.msi "a msi" -c "a.msi
b"; do
  echo x > "$d/files/$stray"
  if attach none v1.2.3; then fail "a file without a checksum was attached: $stray"; fi
  did "" "$stray"
  rm "$d/files/$stray"
done
# a line that is no checksum lists nothing
echo x > "$d/files/b.msi"; echo b.msi >> "$d/files/SUMS"
if attach none v1.2.3; then fail "a file named without a checksum was attached"; fi
did "" "a name without a checksum"
rm "$d/files/b.msi"; (cd "$d/files" && sha256sum a.msi > SUMS)
echo changed > "$d/files/a.msi"
if attach none v1.2.3; then fail "a file that does not match its checksum was attached"; fi
did "" "a wrong checksum"
echo "test-release: ok"
