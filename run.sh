#!/bin/bash
# Runs the prototype on this computer and opens it in the browser.
# Documents and models stay in ./data; nothing is installed system-wide.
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
