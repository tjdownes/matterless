#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Has the packaged matterless-latex and matterless-pdf in <folder> draw one formula and one page, and video-helper, if it is there, open a
# sound file, over their pipes and in their sandbox as
# the app does it: a system call that only drawing needs would otherwise first be missed on a user's computer. macOS and Linux.
# usage: tools/check-helpers.sh <folder of the two programs>
set -eu
dir=$(cd -P "$1" && pwd)
root=$(cd -P "$(dirname "$0")/.." && pwd)

helper() { # helper <name> <arguments>, into a pipe (it may write no file)
  p=$dir/$1; shift
  if [ "$(uname)" = Darwin ]; then /usr/bin/sandbox-exec -D "HELPER=$p" -p "$(cat "$root/src/helper.sb")$more" "$p" "$@"; else "$p" "$@"; fi
}
more=
fail() { echo "check-helpers.sh: $1" >&2; exit 1; }
tmp=$(mktemp -d "${TMPDIR:-/tmp}/matterless-check.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# src/helper_proto.rs and src/latex_proto.rs: length 28, an id, display, 34 pixels per em, black, \frac{1}{2}.
# The program ends with its input, also in the middle of a formula: so that stays open for a moment.
{ printf '\034\000\000\000request1\001\042\000\000\000\000\000\000\377\\frac{1}{2}'; sleep 3; } | helper matterless-latex | cat > "$tmp/formula"
# ready (4 bytes), length, id, size, and more than a few pixels; a refusal has 16 bytes
[ "$(wc -c < "$tmp/formula")" -gt 1000 ] || fail "matterless-latex drew no formula"

# pdf-helper/src/main.rs: the length (8 bytes), the file. Text in a built-in font, a curve and a line, half transparent.
draw='BT /F 40 Tf 5 40 Td (Hi) Tj ET /G gs 1 0 0 rg 0 0 m 50 90 90 50 100 0 c f 0 0 1 RG 3 w 0 99 m 99 0 l S'
cat > "$tmp/pdf" <<PDF
%PDF-1.7
1 0 obj
<</Type/Catalog/Pages 2 0 R>>
endobj
2 0 obj
<</Type/Pages/Kids[3 0 R]/Count 1>>
endobj
3 0 obj
<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents 4 0 R/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/ExtGState<</G<</ca 0.5>>>>>>>>
endobj
4 0 obj
<</Length ${#draw}>>
stream
$draw
endstream
endobj
trailer
<</Size 5/Root 1 0 R>>
%%EOF
PDF
size=$(($(wc -c < "$tmp/pdf")))
# shellcheck disable=SC2059 # the format is meant: two octal escapes made from numbers
{ printf "$(printf '\\%03o\\%03o\\000\\000\\000\\000\\000\\000' $((size % 256)) $((size / 256)))"; cat "$tmp/pdf"; } | helper matterless-pdf 0 100 | cat > "$tmp/page"
grep -aq 'pages=1' "$tmp/page" && [ "$(wc -c < "$tmp/page")" -gt 40000 ] || fail "matterless-pdf drew no page: $(head -c 200 "$tmp/page" | tr -cd ' -~')"
echo "matterless-latex and matterless-pdf in $dir draw in their sandbox"

# video-helper/src/main.rs: the length, a WAV file of 4 silent samples at 8 kHz, and the end of the input. As `ffmpeg_rule` in src/video.rs.
[ -f "$dir/video-helper" ] || exit 0
if [ -d "$dir/../Frameworks" ]; then more="(allow file-read* (subpath \"$(cd -P "$dir/../Frameworks" && pwd)\"))"; else more=$(cat "$root/src/ffmpeg.sb"); fi
printf '\064\0\0\0\0\0\0\0RIFF\054\0\0\0WAVEfmt \020\0\0\0\001\0\001\0\100\037\0\0\200\076\0\0\002\0\020\0data\010\0\0\0\0\0\0\0\0\0\0\0' \
  | helper video-helper play | cat > "$tmp/sound"
grep -aq 'has_audio=1' "$tmp/sound" || fail "video-helper opened no sound file: $(head -c 200 "$tmp/sound" | tr -cd ' -~')"
echo "video-helper in $dir works in its sandbox"
