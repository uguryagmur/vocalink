#!/bin/bash
# Builds dist/VocalInk-linux-x86_64.tar.gz. The programs need the glibc of the
# computer they are built on, or newer: build releases on an old system.
set -euo pipefail
cd "$(dirname "$0")/.."

# The speech engine would otherwise be compiled for the processor of the building
# computer and crash on others. Without it: any x86-64 with AVX2.
export TRANSCRIBE_CMAKE_ARGS=-DGGML_NATIVE=OFF
cargo build --release
target=${CARGO_TARGET_DIR:-target}/release

name=VocalInk-linux-x86_64
stage=dist/$name
rm -rf "$stage"
mkdir -p "$stage"
cp "$target/vocalink" "$target/vocalink-assistant" LICENSE "$stage/"
python3 tools/third-party.py "$stage/THIRD-PARTY.txt"
cp linux/README.txt linux/vocalink.desktop linux/install.sh linux/uninstall.sh "$stage/"
cp assets/brand/icon.svg "$stage/vocalink.svg"
tar -C dist -czf "dist/$name.tar.gz" "$name"
rm -rf "$stage"
echo "Done: $PWD/dist/$name.tar.gz"
