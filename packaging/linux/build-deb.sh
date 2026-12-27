#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Builds target/linux/matterless_<version>_amd64.deb from target/release/matterless with plain dpkg-deb (no extra tool). Run on Debian or
# Ubuntu after `cargo build --release -p matterless --locked`. Build on the OLDEST supported release (CI: ubuntu-22.04, glibc 2.35): the
# computed Depends then say "libc6 (>= 2.35)", so the package installs on that and anything newer.
#
# Depends = what dpkg-shlibdeps finds the binary linking (computed here, never hand-written) + the libraries winit, glutin and rfd open at
# run time with dlopen, which no tool can see (the list below; keep it in step with docs/releasing.md). No network, no downloads, and the
# maintainer script only runs tools that are already installed.
set -euo pipefail
cd -P "$(dirname "$0")/../.."
bin=target/release/matterless
helper=target/release/matterless-signin # the single sign-on window (signin-helper): its WebKitGTK ends up in Depends
latex=target/release/matterless-latex # draws formulas (latex-helper)
pdf=target/release/matterless-pdf # draws PDF pages (pdf-helper)
[ -x "$bin" ] && [ -x "$helper" ] && [ -x "$latex" ] && [ -x "$pdf" ] || { echo "build first: cargo build --release -p matterless -p signin-helper -p latex-helper -p pdf-helper --locked"; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/linux
root=$out/deb-root
rm -rf "$root"
install -d "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/doc/matterless"
install -m 0755 "$bin" "$root/usr/bin/matterless"
strip --strip-unneeded "$root/usr/bin/matterless"
install -m 0755 "$helper" "$root/usr/bin/matterless-signin"
strip --strip-unneeded "$root/usr/bin/matterless-signin"
install -m 0755 "$latex" "$root/usr/bin/matterless-latex"
strip --strip-unneeded "$root/usr/bin/matterless-latex"
install -m 0755 "$pdf" "$root/usr/bin/matterless-pdf"
strip --strip-unneeded "$root/usr/bin/matterless-pdf"
install -m 0644 packaging/linux/matterless.desktop "$root/usr/share/applications/matterless.desktop"
for s in 16 32 64 128 256 512; do
  install -D -m 0644 "assets/logo/app-icon-$s.png" "$root/usr/share/icons/hicolor/${s}x${s}/apps/matterless.png"
done
install -m 0644 LICENSE THIRD-PARTY-NOTICES.md "$root/usr/share/doc/matterless/"
gzip -9n -c CHANGELOG.md > "$root/usr/share/doc/matterless/changelog.gz"
cat > "$root/usr/share/doc/matterless/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: matterless
Source: https://github.com/tjdownes/matterless

Files: *
Copyright: 2026 TJ Downes
License: GPL-3.0+
 The full text is in /usr/share/doc/matterless/LICENSE (GNU General Public License, version 3 or, at your option, any later version).
 The Rust crates compiled into the program have their own licences: see THIRD-PARTY-NOTICES.md in this directory.
COPY
chmod 0644 "$root/usr/share/doc/matterless/copyright" "$root/usr/share/doc/matterless/changelog.gz"
# Linked libraries: dpkg-shlibdeps wants a debian/control and a debian/ directory to exist
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/debian"
printf 'Source: matterless\n\nPackage: matterless\nArchitecture: amd64\n' > "$tmp/debian/control"
linked=$(cd "$tmp" && dpkg-shlibdeps -O -e"$OLDPWD/$root/usr/bin/matterless" -e"$OLDPWD/$root/usr/bin/matterless-signin" -e"$OLDPWD/$root/usr/bin/matterless-latex" -e"$OLDPWD/$root/usr/bin/matterless-pdf" | sed -n 's/^shlibs:Depends=//p')
[ -n "$linked" ] || { echo "dpkg-shlibdeps found nothing"; exit 1; }
# Opened with dlopen at run time: Wayland and X11 windowing (winit), OpenGL/EGL (glutin), the keyboard map, and the file dialogs go through xdg-desktop-portal over D-Bus (rfd, no GTK; see Recommends)
dlopened="libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6, libxrandr2, libgl1, libegl1"
cat > "$root/DEBIAN/control" <<CTRL
Package: matterless
Version: $version
Architecture: amd64
Maintainer: TJ Downes <273720+tjdownes@users.noreply.github.com>
Section: net
Priority: optional
Homepage: https://github.com/tjdownes/matterless
Installed-Size: $(du -sk "$root" | cut -f1)
Depends: $linked, $dlopened
Recommends: gnome-keyring | kwalletd5 | kwalletd6 | keepassxc, xdg-desktop-portal, hunspell-en-us
Description: Native desktop client for Mattermost
 matterless is a fast, native Mattermost client written in Rust with egui.
 The session token is kept in the desktop's secret service (gnome-keyring,
 KWallet or KeePassXC). Without one an error is shown and the sign-in is not
 kept; set MATTERLESS_NO_KEYCHAIN=1 to keep nothing on purpose.
 Video previews are not available on Linux yet. It registers itself as the
 handler for mattermost:// links (the official Mattermost client uses them too).
CTRL
cat > "$root/DEBIAN/postinst" <<'POST'
#!/bin/sh
set -e
# Refresh the desktop caches when the tools exist; never fails the install, never touches the network
if [ "$1" = configure ]; then
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
POST
cat > "$root/DEBIAN/postrm" <<'POST'
#!/bin/sh
set -e
if [ "$1" = remove ]; then
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
POST
chmod 0755 "$root/DEBIAN/postinst" "$root/DEBIAN/postrm"
find "$root" -type d -exec chmod 0755 {} +
# Reproducible: every file gets the commit time (dpkg-deb stores mtimes)
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
export SOURCE_DATE_EPOCH
find "$root" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
deb="$out/matterless_${version}_amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$root" "$deb"
rm -rf "$root"
echo "$deb"
