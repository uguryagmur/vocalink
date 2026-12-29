#!/usr/bin/env bash
# Downloads models for the tests of the workflows, at the revision and with the
# checksum that src/models/catalog.rs names (needs no build):
#     tools/get-models.sh FOLDER ID...
# A file that is not what the catalog says is removed, and the script fails.
set -euo pipefail
catalog=$(dirname "$0")/../src/models/catalog.rs
folder=$1
shift
mkdir -p "$folder"
for id in "$@"; do
    # "repo revision path sha256" for each file of the model.
    files=$(awk -v id="\"$id\"," '
        function value() { split($0, part, "\""); return part[2] }
        /ModelSpec \{/ { on = 0 }
        $1 == "id:" { on = ($2 == id) }
        on && $1 == "repo:" { repo = value() }
        on && $1 == "revision:" { revision = value() }
        on && /path: "/ { path = value() }
        on && /sha256: "/ { print repo, revision, path, value() }' "$catalog")
    [ -n "$files" ] || { echo "$id: not in the catalog" >&2; exit 1; }
    while read -r repo revision path sha256; do
        file=$folder/${path##*/}
        curl -sfL --retry 5 --retry-all-errors --retry-delay 5 -o "$file" \
            "https://huggingface.co/$repo/resolve/$revision/$path"
        # Macs have `shasum`, the others `sha256sum`.
        sum=$(if command -v sha256sum >/dev/null; then sha256sum <"$file"; else shasum -a 256 <"$file"; fi)
        [ "${sum%% *}" = "$sha256" ] ||
            { rm -f "$file"; echo "$path: not the file the catalog names" >&2; exit 1; }
        echo "$file"
    done <<<"$files"
done
