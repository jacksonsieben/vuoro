#!/bin/sh
# Bump PKGBUILD to a published release and refresh checksums and .SRCINFO.
# usage: packaging/aur/update.sh 0.1.1
set -eu
cd "$(dirname "$0")"
v=${1:?version, e.g. 0.1.1}
base="https://github.com/jacksonsieben/vuoro/releases/download/v$v"
sum() { curl -fsSL "$base/$1" | sha256sum | cut -d' ' -f1; }
x64=$(sum "vuoro_${v}_amd64.deb")
arm=$(sum "vuoro_${v}_arm64.deb")
sed -i -e "s/^pkgver=.*/pkgver=$v/" -e "s/^pkgrel=.*/pkgrel=1/" \
  -e "s/^sha256sums_x86_64=.*/sha256sums_x86_64=('$x64')/" \
  -e "s/^sha256sums_aarch64=.*/sha256sums_aarch64=('$arm')/" PKGBUILD
makepkg --printsrcinfo > .SRCINFO
echo "PKGBUILD at $v; push PKGBUILD and .SRCINFO to ssh://aur@aur.archlinux.org/vuoro-bin.git"
