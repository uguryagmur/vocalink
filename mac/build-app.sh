#!/bin/bash
# Run on the Mac: builds dist/VocalInk.app. Free; needs no Apple developer account.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! xcode-select -p >/dev/null 2>&1; then
    echo "First install Apple's command line tools:  xcode-select --install"
    exit 1
fi
if ! command -v cargo >/dev/null; then
    echo "First install Rust from https://rustup.rs, then open a new Terminal."
    exit 1
fi
# cmake (needed once, to compile the speech engine) is kept inside this folder.
if ! command -v cmake >/dev/null; then
    # A .tools folder copied from another computer does not work, so test it.
    .tools/bin/cmake --version >/dev/null 2>&1 ||
        { rm -rf .tools && python3 -m venv .tools && .tools/bin/pip install -q cmake; }
    PATH="$PWD/.tools/bin:$PATH"
fi

cargo build --release --locked

app=dist/VocalInk.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
# The version is written in one place, Cargo.toml.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml"; exit 1; }
sed "s/@VERSION@/$version/g" mac/Info.plist > "$app/Contents/Info.plist"
cp target/release/vocalink "$app/Contents/MacOS/vocalink"
# The program that runs the command helper; it has to sit next to vocalink.
cp target/release/vocalink-assistant "$app/Contents/MacOS/vocalink-assistant"

mkdir -p "$app/Contents/Resources" target/icon.iconset
for size in 16 32 128 256 512; do
    sips -z $size $size assets/brand/icon-1024.png --out target/icon.iconset/icon_${size}x${size}.png >/dev/null
    sips -z $((size * 2)) $((size * 2)) assets/brand/icon-1024.png --out target/icon.iconset/icon_${size}x${size}@2x.png >/dev/null
done
iconutil -c icns target/icon.iconset -o "$app/Contents/Resources/VocalInk.icns"

# Apple's dictation is optional: the app works with the local models without it.
if ! swiftc -O -parse-as-library mac/apple-dictation.swift \
    -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker "$app/Contents/Info.plist" \
    -o "$app/Contents/MacOS/apple-dictation"; then
    [ -z "${STRICT:-}" ] || exit 1
    echo "WARNING: the Apple dictation helper did not compile; the app will offer local models only."
    rm -f "$app/Contents/MacOS/apple-dictation"
fi

cp LICENSE "$app/Contents/Resources/"
python3 tools/third-party.py "$app/Contents/Resources/THIRD-PARTY.txt"
# Signed from the inside out, with the hardened runtime. Ad hoc, unless
# MAC_SIGN_ID names a Developer ID certificate in a keychain.
id=${MAC_SIGN_ID:--}
stamp=--timestamp
[ "$id" != - ] || stamp=--timestamp=none
sign() { codesign --force --options runtime "$stamp" --sign "$id" "$@"; }
[ ! -e "$app/Contents/MacOS/apple-dictation" ] || sign "$app/Contents/MacOS/apple-dictation"
sign "$app/Contents/MacOS/vocalink-assistant"
# Signs vocalink too, the program of the bundle: it uses the microphone.
sign --entitlements mac/entitlements.plist "$app"
echo "Done: $PWD/$app  — drag it to Applications and double-click."
