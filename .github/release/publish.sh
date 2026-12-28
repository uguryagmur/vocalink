#!/usr/bin/env bash
# Puts files into the release vX.Y.Z, making it if it is not there, and brings
# its checksums and notes up to date. Run again, it adds what has come since.
#     publish.sh X.Y.Z COMMIT FOLDER-WITH-FILES
# With DRY_RUN=1 nothing is changed on GitHub: it prints what it would do.
set -euo pipefail
version=$1 commit=$2 files=$(cd "$3" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
tag=v$version
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if gh release view "$tag" >/dev/null 2>&1; then
    # What is published stays as it is; only what is missing is added.
    gh release download "$tag" --pattern 'VocalInk-*' --dir "$work" 2>/dev/null || true
    there=1
else
    there=
fi
new=()
for file in "$files"/VocalInk-*; do
    [ -e "$file" ] || continue
    name=$(basename "$file")
    [ -e "$work/$name" ] && continue
    cp "$file" "$work/$name"
    new+=("$work/$name")
done
[ "${#new[@]}" -gt 0 ] || { echo "nothing new for $tag"; exit 0; }
(cd "$work" && sha256sum VocalInk-* >SHA256SUMS)
"$here/notes.sh" "$version" $(cd "$work" && echo VocalInk-*) >"$work/notes.md"

if [ -n "${DRY_RUN:-}" ]; then
    echo "DRY RUN: $tag at $commit would get:"
    (cd "$work" && ls -l VocalInk-* && cat SHA256SUMS)
    echo "--- notes:"
    cat "$work/notes.md"
    exit 0
fi
# A draft until the files are up, so that no link ever finds it half filled.
if [ -z "$there" ]; then
    gh release create "$tag" --draft --target "$commit" --title "VocalInk $version" --notes-file "$work/notes.md"
fi
gh release upload "$tag" "${new[@]}" "$work/SHA256SUMS" --clobber
gh release edit "$tag" --draft=false --notes-file "$work/notes.md"
