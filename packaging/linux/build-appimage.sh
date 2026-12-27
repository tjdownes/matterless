#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Builds target/linux/matterless-<version>-x86_64.AppImage from target/release/matterless, matterless-signin, matterless-latex and matterless-pdf: the binaries, the desktop
# file, the icon and the notices, nothing else. No libraries are bundled (so single sign-on works only where the system has WebKitGTK 4.1,
# libwebkit2gtk-4.1-0; without it the app says it is unavailable): it uses the system's ALSA, Wayland/X11 and libc, so build it on the OLDEST distro
# you support (CI: ubuntu-22.04, glibc 2.35 = the minimum). Install those libraries first (the Depends of the .deb list them).
# Needs FUSE 2 to run; without it: `./matterless-*.AppImage --appimage-extract-and-run`.
# Update information: none embedded. Updates are done by the app's own signed updater (spec 072 phase 2), not by appimageupdate; to switch
# that on later, pass `-u "gh-releases-zsync|tjdownes|matterless|latest|matterless-*x86_64.AppImage.zsync"` to appimagetool below.
set -euo pipefail
cd -P "$(dirname "$0")/../.."
bin=target/release/matterless
helper=target/release/matterless-signin
latex=target/release/matterless-latex
pdf=target/release/matterless-pdf
[ -x "$bin" ] && [ -x "$helper" ] && [ -x "$latex" ] && [ -x "$pdf" ] || { echo "build first: cargo build --release -p matterless -p signin-helper -p latex-helper -p pdf-helper --locked"; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/linux
# appimagetool 1.9.1, release asset read with `gh api repos/AppImage/appimagetool/releases` on 2026-12-21 and hashed after download
tool_url=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
# the tool lives outside target/linux so no output glob (CI artifacts, release upload) can pick it up
mkdir -p "$out" target/linux-tools
tool=target/linux-tools/appimagetool-1.9.1-x86_64.AppImage
# the program at the start of every AppImage, which unpacks and starts it. Without --runtime-file the tool downloads the newest one, unchecked.
# Release 20251108; the sha256 is the asset's `digest` in `gh api repos/AppImage/type2-runtime/releases`, read on 2026-12-25
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
runtime=target/linux-tools/runtime-20251108-x86_64
fetch() { # fetch <url> <sha256> <file>
  if [ ! -f "$3" ]; then
    curl --fail --location --proto '=https' --tlsv1.2 --silent --show-error -o "$3.part" "$1"
    mv "$3.part" "$3"
  fi
  echo "$2  $3" | sha256sum -c - || { rm -f "$3"; exit 1; }
}
fetch "$tool_url" "$tool_sha256" "$tool"
fetch "$runtime_url" "$runtime_sha256" "$runtime"
chmod +x "$tool"
dir=$out/AppDir
rm -rf "$dir"
install -d "$dir/usr/bin" "$dir/usr/share/doc/matterless"
install -m 0755 "$bin" "$dir/usr/bin/matterless"
strip --strip-unneeded "$dir/usr/bin/matterless"
install -m 0755 "$helper" "$dir/usr/bin/matterless-signin"
strip --strip-unneeded "$dir/usr/bin/matterless-signin"
install -m 0755 "$latex" "$dir/usr/bin/matterless-latex"
strip --strip-unneeded "$dir/usr/bin/matterless-latex"
install -m 0755 "$pdf" "$dir/usr/bin/matterless-pdf"
strip --strip-unneeded "$dir/usr/bin/matterless-pdf"
install -m 0644 packaging/linux/matterless.desktop "$dir/matterless.desktop"
install -m 0644 assets/logo/app-icon-256.png "$dir/matterless.png"
ln -s matterless.png "$dir/.DirIcon"
install -m 0644 LICENSE THIRD-PARTY-NOTICES.md "$dir/usr/share/doc/matterless/"
cat > "$dir/AppRun" <<'RUN'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/usr/bin/matterless" "$@"
RUN
chmod 0755 "$dir/AppRun"
appimage="$out/matterless-$version-x86_64.AppImage"
# The tool is itself an AppImage: run it extracted so the build needs no FUSE (CI runners have none)
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)} ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream --runtime-file "$runtime" "$dir" "$appimage"
rm -rf "$dir"
echo "$appimage"
