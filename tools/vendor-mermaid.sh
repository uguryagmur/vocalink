#!/bin/bash
# Takes ui/vendor/mermaid.min.js, the diagram library, from its npm package:
#     tools/vendor-mermaid.sh 13.0.0
# Writes the file, its licence with the notices of the code Mermaid adapted, and
# the checksum in the test of src/diagram.rs. Only needed to change the version:
# the result is kept in git, so building VocalInk needs no internet.
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?which version of Mermaid?}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Downloads a package, checks it against the registry's checksum, unpacks it.
package() { # name, version, folder
    local tarball sum
    read -r tarball sum < <(curl -sf --retry 5 "https://registry.npmjs.org/$1/$2" |
        python3 -c 'import json,sys; d=json.load(sys.stdin)["dist"]; print(d["tarball"], d["integrity"])')
    curl -sf --retry 5 -o "$work/package.tgz" "$tarball"
    [ "sha512-$(openssl dgst -sha512 -binary "$work/package.tgz" | base64 | tr -d '\n')" = "$sum" ] ||
        { echo "$1 $2: not the file the registry names" >&2; exit 1; }
    mkdir -p "$3"
    tar -xzf "$work/package.tgz" -C "$3" --strip-components=1
}

package mermaid "$version" "$work/mermaid"
file=$work/mermaid/dist/mermaid.min.js
sum=$(sha256sum <"$file")
sum=${sum%% *}
{
    cat <<TEXT
Mermaid $version (MIT), dist/mermaid.min.js of the npm package, unchanged.
Source: https://registry.npmjs.org/mermaid/-/mermaid-$version.tgz
sha256 of mermaid.min.js: $sum
(src/diagram.rs has a test that fails when the file changes.)

It has no third-party packages; the code it adapted from others is listed
below, from the notices of its own packages.


TEXT
    cat "$work/mermaid/LICENSE"
    # Its own packages are built into the file; their notices are not.
    python3 -c 'import json,sys
for name, version in sorted(json.load(open(sys.argv[1]))["dependencies"].items()):
    if name.startswith("@mermaid-js/"): print(name, version)' "$work/mermaid/package.json" |
        while read -r name version_of; do
            package "$name" "$version_of" "$work/$name"
            for notice in "$work/$name"/THIRD_PARTY_NOTICES*; do
                [ ! -e "$notice" ] || { echo; cat "$notice"; }
            done
        done
} >"$work/LICENSE"

old=$(sed -n 's/^sha256 of mermaid.min.js: //p' ui/vendor/mermaid.LICENSE)
grep -q "$old" src/diagram.rs || { echo "src/diagram.rs does not name $old" >&2; exit 1; }
cp "$file" ui/vendor/mermaid.min.js
cp "$work/LICENSE" ui/vendor/mermaid.LICENSE
sed -i.bak "s/$old/$sum/" src/diagram.rs
rm src/diagram.rs.bak
echo "Mermaid $version is in ui/vendor. Check what changed (git diff --stat), then ./test.sh."
