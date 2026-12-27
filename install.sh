#!/bin/sh
# Install vuoro, the digital KVM, from the latest GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/jacksonsieben/vuoro/main/install.sh | sh
#
# Linux: the system package where there is one (.deb on Debian/Ubuntu, .rpm
# on Fedora/openSUSE), else the AppImage in ~/.local/bin with a menu entry.
# macOS: vuoro.app into /Applications.
# Then it starts vuoro, which walks you through the rest.
#
# VUORO_VERSION=v0.1.0 picks a release; VUORO_FORMAT=appimage forces the
# AppImage on Linux.

set -eu

REPO="jacksonsieben/vuoro"
VERSION="${VUORO_VERSION:-latest}"

say() { printf '\033[1;32m›\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31m✗\033[0m %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "this needs $1"; }

need curl
need uname

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

if [ "$VERSION" = latest ]; then
  api="https://api.github.com/repos/$REPO/releases/latest"
else
  api="https://api.github.com/repos/$REPO/releases/tags/$VERSION"
fi
say "Looking up the $VERSION release"
curl -fsSL "$api" -o "$tmp/release.json" || die "could not reach GitHub ($api)"
tag=$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$tmp/release.json" | head -n1)
[ -n "$tag" ] || die "no release found"

# The download URL of the first asset whose name matches the regex $1.
asset() {
  grep -o '"browser_download_url": *"[^"]*"' "$tmp/release.json" |
    sed 's/.*"\(https[^"]*\)"/\1/' | grep -E "$1" | head -n1
}

fetch() { # url -> path in $tmp
  out="$tmp/$(basename "$1")"
  say "Downloading $(basename "$1")"
  curl -fL --progress-bar "$1" -o "$out" || die "download failed"
  echo "$out"
}

sudo_() {
  if [ "$(id -u)" = 0 ]; then "$@"; else need sudo; sudo "$@"; fi
}

os=$(uname -s)
arch=$(uname -m)

case "$os" in
Linux)
  case "$arch" in
  x86_64 | amd64) deb=amd64 rpm=x86_64 img=amd64 ;;
  aarch64 | arm64) deb=arm64 rpm=aarch64 img=aarch64 ;;
  *) die "no Linux build for $arch yet" ;;
  esac

  id=""
  like=""
  if [ -r /etc/os-release ]; then
    id=$(. /etc/os-release && echo "${ID:-}")
    like=$(. /etc/os-release && echo "${ID_LIKE:-}")
  fi
  format="${VUORO_FORMAT:-}"
  if [ -z "$format" ]; then
    case " $id $like " in
    *" debian "* | *" ubuntu "*) command -v apt-get >/dev/null && format=deb ;;
    *" fedora "* | *" rhel "* | *" suse "* | *" opensuse "*) format=rpm ;;
    *" arch "*)
      if command -v yay >/dev/null || command -v paru >/dev/null; then
        say "On Arch, the AUR package keeps vuoro updated: yay -S vuoro-bin"
      fi
      ;;
    esac
    format=${format:-appimage}
  fi

  case "$format" in
  deb)
    url=$(asset "_${deb}\.deb$") || true
    [ -n "$url" ] || die "no .deb for $arch in $tag"
    f=$(fetch "$url")
    say "Installing the .deb (asks for your password)"
    sudo_ apt-get install -y "$f"
    bin=vuoro
    ;;
  rpm)
    url=$(asset "\.${rpm}\.rpm$") || true
    [ -n "$url" ] || die "no .rpm for $arch in $tag"
    f=$(fetch "$url")
    say "Installing the .rpm (asks for your password)"
    if command -v dnf >/dev/null; then
      sudo_ dnf install -y "$f"
    elif command -v zypper >/dev/null; then
      sudo_ zypper --non-interactive install --allow-unsigned-rpm "$f"
    else
      sudo_ rpm -U --replacepkgs "$f"
    fi
    bin=vuoro
    ;;
  appimage)
    url=$(asset "_${img}\.AppImage$") || true
    [ -n "$url" ] || die "no AppImage for $arch in $tag"
    f=$(fetch "$url")
    dir="$HOME/.local/bin"
    mkdir -p "$dir" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/128x128/apps"
    install -m 755 "$f" "$dir/vuoro.AppImage"
    curl -fsSL "https://raw.githubusercontent.com/$REPO/$tag/app/src-tauri/icons/128x128.png" \
      -o "$HOME/.local/share/icons/hicolor/128x128/apps/vuoro.png" || true
    cat >"$HOME/.local/share/applications/vuoro.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=vuoro
Comment=A digital KVM: your monitors follow your keyboard
Exec=$dir/vuoro.AppImage
Icon=vuoro
Categories=Utility;
Terminal=false
EOF
    command -v update-desktop-database >/dev/null &&
      update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
    bin="$dir/vuoro.AppImage"
    say "Installed to $bin"
    case ":$PATH:" in *":$dir:"*) ;; *) say "Tip: add $dir to your PATH to run it from a terminal" ;; esac
    ;;
  *) die "unknown VUORO_FORMAT=$format (deb, rpm or appimage)" ;;
  esac

  say "Starting vuoro"
  (setsid "$bin" >/dev/null 2>&1 &) || ("$bin" >/dev/null 2>&1 &)
  ;;

Darwin)
  case "$arch" in
  arm64) pat="_aarch64\.dmg$" ;;
  x86_64) pat="_x64\.dmg$" ;;
  *) die "no macOS build for $arch" ;;
  esac
  url=$(asset "$pat") || true
  [ -n "$url" ] || die "no .dmg for $arch in $tag"
  f=$(fetch "$url")
  mnt="$tmp/mnt"
  mkdir -p "$mnt"
  hdiutil attach -nobrowse -quiet -mountpoint "$mnt" "$f"
  say "Copying vuoro.app to /Applications"
  rm -rf /Applications/vuoro.app
  cp -R "$mnt/vuoro.app" /Applications/
  hdiutil detach -quiet "$mnt"
  # Not notarized yet: clear the download quarantine so it opens.
  xattr -dr com.apple.quarantine /Applications/vuoro.app 2>/dev/null || true
  say "Starting vuoro"
  open /Applications/vuoro.app
  ;;

*)
  die "unsupported system $os; on Windows run: irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex"
  ;;
esac

say "vuoro $tag is installed. It lives in your tray."
