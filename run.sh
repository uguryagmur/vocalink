#!/bin/bash
# Builds VocalInk from this folder and opens it; nothing is installed system-wide.
# Documents are kept in ~/VocalInk, or in ./data where they were kept there before.
set -euo pipefail
cd "$(dirname "$0")"
if ! command -v cmake >/dev/null; then
    # A .tools folder copied from another computer does not work, so test it.
    .tools/bin/cmake --version >/dev/null 2>&1 ||
        { rm -rf .tools && python3 -m venv .tools && .tools/bin/pip install -q cmake; }
    PATH="$PWD/.tools/bin:$PATH"
fi
cargo build --release
exec target/release/vocalink "$@"
