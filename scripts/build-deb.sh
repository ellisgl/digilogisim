#!/usr/bin/env bash
# Packs a Linux download as a Debian package, for the kind of processor this
# computer has.
#
#   scripts/build-deb.sh FOLDER
#
# FOLDER is the unpacked download: dls, digilogisim, examples, source and so
# on. The package is written to the current directory as
# digilogisim_VERSION_ARCHITECTURE.deb (amd64 or arm64). Needs dpkg-dev.
#
# The folder goes to /usr/lib/digilogisim as it is, since the programs look
# beside themselves for the source and the examples; /usr/bin has links to
# the programs.
set -euo pipefail
from=$(realpath "$1")
linux=$(realpath "$(dirname "$0")/../packaging/linux")
version=$("$from/dls" --version | sed 's/^dls //')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "dls gives no version: $version" >&2; exit 1; }
arch=$(dpkg --print-architecture)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root
lib=$root/usr/lib/digilogisim
doc=$root/usr/share/doc/digilogisim
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$lib" "$doc"
cp -r "$from/." "$lib"
# By this list the editor would update itself, which here is up to apt.
rm -f "$lib/files.sha256"
ln -s ../lib/digilogisim/dls ../lib/digilogisim/digilogisim "$root/usr/bin/"
ln -s ../../../lib/digilogisim/examples "$doc/examples"
cp "$from/LICENSE" "$doc/copyright"
install -D -t "$root/usr/share/applications" "$linux/Digilogisim.desktop"
install -D -t "$root/usr/share/icons/hicolor/scalable/apps" "$linux/digilogisim.svg"
find "$root" -type d -exec chmod 755 {} +
find "$root" -type f -exec chmod 644 {} +
chmod 755 "$lib/dls" "$lib/digilogisim"

# The libraries the programs are linked with, in the versions they need,
# and those the window toolkit loads as it starts.
mkdir "$work/debian"
echo "Source: digilogisim" > "$work/debian/control"
linked=$(cd "$work" && dpkg-shlibdeps -O "$lib/dls" "$lib/digilogisim" | sed -n 's/^shlibs:Depends=//p')
[[ -n $linked ]] || { echo "dpkg-shlibdeps found no libraries" >&2; exit 1; }
loaded="libegl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0"

cat > "$root/DEBIAN/control" <<END
Package: digilogisim
Version: $version
Architecture: $arch
Maintainer: Digilogisim <noreply@github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $linked, $loaded
Recommends: libvulkan1, mesa-vulkan-drivers, xdg-desktop-portal
Suggests: rustup, gcc
Section: electronics
Priority: optional
Homepage: https://github.com/ellisgl/digilogisim
Description: digital logic simulator and schematic editor
 Draw circuits from gates, TTL chips, memories and whole processors, run
 them, and watch their signals. Comes with example computers.
 .
 The editor is digilogisim; dls checks, tests, runs and compiles circuits
 from the command line. To compile a circuit to a program of its own, a
 Rust toolchain is needed too.
END
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
chmod 644 "$root"/DEBIAN/*

# xz, as older versions of Debian cannot read Ubuntu's usual zstd.
dpkg-deb --root-owner-group -Zxz --build "$root" "digilogisim_${version}_$arch.deb"
