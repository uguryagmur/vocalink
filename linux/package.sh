#!/bin/bash
# Builds dist/VocalInk-linux-x86_64.tar.gz, .deb and .rpm (the last two where
# dpkg-deb and rpmbuild are installed). Needs the development files of
# WebKitGTK 4.1 and GTK 3. The programs need the glibc of the computer they are
# built on, or newer: build releases on an old system.
set -euo pipefail
cd "$(dirname "$0")/.."

# The speech engine would otherwise be compiled for the processor of the building
# computer and crash on others. Without it: any x86-64 with AVX2.
export TRANSCRIBE_CMAKE_ARGS=-DGGML_NATIVE=OFF
cargo build --release --locked -p vocalink -p vocalink-assistant --features vocalink/window
target=${CARGO_TARGET_DIR:-target}/release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml"; exit 1; }
programs=("$target/vocalink" "$target/vocalink-window" "$target/vocalink-assistant")

mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 tools/third-party.py "$work/THIRD-PARTY.txt"

name=VocalInk-linux-x86_64
stage=$work/$name
mkdir "$stage"
cp "${programs[@]}" LICENSE "$work/THIRD-PARTY.txt" "$stage/"
cp linux/README.txt linux/vocalink.desktop linux/install.sh linux/uninstall.sh "$stage/"
cp assets/brand/icon.svg "$stage/vocalink.svg"
tar -C "$work" -czf "dist/$name.tar.gz" "$name"

# What the .deb and the .rpm put on the computer.
root=$work/root
mkdir -p "$root/usr/bin" "$root/usr/lib/vocalink" "$root/usr/share/applications" \
    "$root/usr/share/icons/hicolor/scalable/apps" "$root/usr/share/doc/vocalink"
install -m 755 "${programs[@]}" "$root/usr/lib/vocalink/"
install -m 755 linux/launcher.sh "$root/usr/bin/vocalink"
sed 's|@BIN@|vocalink|' linux/vocalink.desktop >"$root/usr/share/applications/vocalink.desktop"
install -m 644 assets/brand/icon.svg "$root/usr/share/icons/hicolor/scalable/apps/vocalink.svg"
install -m 644 LICENSE "$work/THIRD-PARTY.txt" "$root/usr/share/doc/vocalink/"

if command -v dpkg-deb >/dev/null; then
    cp -r "$root" "$work/deb"
    mkdir "$work/deb/DEBIAN"
    size=$(du -sk "$root" | cut -f1)
    sed "s/@VERSION@/$version/; s/@SIZE@/$size/" linux/deb-control >"$work/deb/DEBIAN/control"
    dpkg-deb --root-owner-group --build "$work/deb" "dist/$name.deb"
else
    echo "SKIPPED the .deb: dpkg-deb is not installed"
fi
if command -v rpmbuild >/dev/null; then
    rpmbuild -bb --quiet --define "_topdir $work/rpm" --define "version $version" \
        --define "root $root" linux/vocalink.spec
    cp "$work"/rpm/RPMS/x86_64/*.rpm "dist/$name.rpm"
else
    echo "SKIPPED the .rpm: rpmbuild is not installed"
fi
echo "Done:" dist/"$name".*
