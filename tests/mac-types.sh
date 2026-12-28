#!/usr/bin/env bash
# Would the program compile on a Mac? Checks the types of its Mac code on another
# system, in seconds, because GitHub's Macs can take long to get. The C and C++ parts
# are not looked at: stand-ins for Apple's tools write empty files. The assistant
# helper (llm/) needs Apple's headers and is left out.
#
#     rustup target add aarch64-apple-darwin     # once
#     tests/mac-types.sh
set -euo pipefail
cd "$(dirname "$0")/.."
target=aarch64-apple-darwin
if [ "$(uname)" = Darwin ]; then
    echo "not needed on a Mac"
    exit 0
fi
if ! [ -d "$(rustc --print sysroot)/lib/rustlib/$target/lib" ]; then
    echo "SKIPPED types of the Mac code: run \`rustup target add $target\` once"
    exit 0
fi

tools=$(mktemp -d)
trap 'rm -r "$tools"' EXIT
cat > "$tools/cc" <<'STUB'
#!/bin/bash
out= prev=
for a in "$@"; do
    [ "$prev" = -o ] && out=$a
    case "$a" in *.a) out=$a ;; esac
    prev=$a
done
if [ -n "$out" ]; then mkdir -p "$(dirname "$out")" && : > "$out"; fi
STUB
# The speech engine's build asks for a list of what to link.
cat > "$tools/cmake" <<'STUB'
#!/bin/bash
mkdir -p "$OUT_DIR/lib"
echo '{"version": "", "commit": "", "shared": false, "backend_dl": false, "module_dir": null,
"backends": ["cpu"], "metal_embed": false, "include_dir": "include", "lib_dir": "lib",
"libraries": [], "library_paths": [], "system_libs": [], "frameworks": [], "link_flags": []}' \
    > "$OUT_DIR/lib/transcribe-link.json"
STUB
chmod +x "$tools/cc" "$tools/cmake"

export CC_aarch64_apple_darwin="$tools/cc" CXX_aarch64_apple_darwin="$tools/cc"
export AR_aarch64_apple_darwin="$tools/cc" RANLIB_aarch64_apple_darwin="$tools/cc"
export CMAKE="$tools/cmake" SDKROOT="$tools" CARGO_TARGET_DIR="${MAC_TARGET_DIR:-target/mac-types}"
cargo check --locked -p vocalink --lib --bins --tests --target "$target"
