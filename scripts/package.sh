#!/bin/bash
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
cargo build --locked --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
arch=$(dpkg --print-architecture)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg="$work/pkg"
doc="$pkg/usr/share/doc/rustbird"
mkdir -p "$pkg/DEBIAN" "$work/debian" "$doc" dist
install -Dm755 target/release/rustbird "$pkg/usr/bin/rustbird"
install -Dm644 ui/rustbird.desktop "$pkg/usr/share/applications/rustbird.desktop"
install -Dm644 ui/rustbird.svg "$pkg/usr/share/icons/hicolor/scalable/apps/rustbird.svg"
install -m644 NOTICE.md README.md docs/PARIDAD.md "$doc/"
install -m644 LICENSE "$doc/copyright"
python3 scripts/licenses.py | gzip -n -9 > "$doc/third-party-licenses.txt.gz"
cat > "$work/debian/control" <<'CONTROL'
Source: rustbird
Section: mail
Priority: optional
Maintainer: Rustbird contributors <rustbird@localhost>

Package: rustbird
Architecture: any
Description: Native mail client
CONTROL
deps=$(cd "$work" && dpkg-shlibdeps -O -e"$pkg/usr/bin/rustbird")
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: rustbird
Version: $version
Section: mail
Priority: optional
Architecture: $arch
Maintainer: Rustbird contributors <rustbird@localhost>
Depends: ${deps#shlibs:Depends=}, libqt5svg5, ca-certificates
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Description: Cliente de correo para Ubuntu
 Correo local y multicuenta IMAP, POP3 y SMTP, contactos y calendario.
CONTROL
dpkg-deb --root-owner-group --build "$pkg" "dist/rustbird_$version"_"$arch.deb"
