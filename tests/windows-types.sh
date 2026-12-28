#!/usr/bin/env bash
# Would the program compile on Windows? Checks the types of its Windows code on
# another system, in seconds, because a run on GitHub takes long. The C and C++
# parts are not looked at: stand-ins for Microsoft's tools write empty files. The
# assistant helper (llm/) needs Microsoft's headers and is left out; the sandbox
# and the threads it shares are checked as part of the program.
#
#     rustup target add x86_64-pc-windows-msvc     # once
#     tests/windows-types.sh
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-msvc
if [ "${OS:-}" = Windows_NT ]; then
    echo "not needed on Windows"
    exit 0
fi
if ! [ -d "$(rustc --print sysroot)/lib/rustlib/$target/lib" ]; then
    echo "SKIPPED types of the Windows code: run \`rustup target add $target\` once"
    exit 0
fi

tools=$(mktemp -d)
trap 'rm -r "$tools"' EXIT
cat > "$tools/cc" <<'STUB'
#!/bin/bash
out= prev=
for a in "$@"; do
    [ "$prev" = -o ] && out=$a
    case "$a" in
    -out:* | /out:* | -OUT:* | /OUT:*) out=${a#*:} ;;
    -Fo* | /Fo*) out=${a#???} ;;
    *.lib) out=${out:-$a} ;;
    esac
    prev=$a
done
if [ -n "$out" ]; then mkdir -p "$(dirname "$out")" && : > "$out"; fi
STUB
# The resource compiler: the icon is not looked at.
cat > "$tools/rc" <<'STUB'
#!/bin/bash
prev=
for a in "$@"; do
    case "$prev" in /fo | -fo | -FO | /FO) : > "$a" ;; esac
    case "$a" in /fo?* | -fo?*) : > "${a#???}" ;; esac
    prev=$a
done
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
chmod +x "$tools/cc" "$tools/cmake" "$tools/rc"

export CC_x86_64_pc_windows_msvc="$tools/cc" CXX_x86_64_pc_windows_msvc="$tools/cc"
export AR_x86_64_pc_windows_msvc="$tools/cc" CMAKE="$tools/cmake" RC="$tools/rc"
# Or it looks for Visual Studio.
export CMAKE_GENERATOR=Ninja
export CARGO_TARGET_DIR="${WINDOWS_TARGET_DIR:-target/windows-types}"
cargo check --locked -p vocalink --lib --bins --tests --target "$target"
