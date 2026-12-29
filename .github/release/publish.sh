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

assets= draft= begun=
if state=$(gh release view "$tag" --json isDraft,targetCommitish --jq '.isDraft, .targetCommitish' 2>/dev/null); then
    { read -r draft; read -r begun; } <<<"$state"
    assets=$(gh release view "$tag" --json assets --jq '.assets[].name')
fi
# A draft is what a run that failed left behind: nobody has seen it. One of this
# commit is completed; one of older code is replaced.
if [ "$draft" = true ] && [ "$begun" != "$commit" ]; then
    echo "replacing the unfinished draft of $tag, made from $begun"
    [ -n "${DRY_RUN:-}" ] || gh release delete "$tag" --yes
    draft= assets= state=
fi
if [ -n "$state" ]; then
    # What is published stays as it is; only what is missing is added. Without
    # all of it SHA256SUMS would forget files, so a failed download stops here.
    if grep -q '^VocalInk-' <<<"$assets"; then
        gh release download "$tag" --pattern 'VocalInk-*' --dir "$work"
    fi
    there=1
else
    there=
fi
new=()
for file in "$files"/VocalInk-*; do
    [ -e "$file" ] || continue
    name=$(basename "$file")
    # In a draft an upload may have stopped half way: the new file takes over.
    [ -e "$work/$name" ] && [ "$draft" != true ] && continue
    cp "$file" "$work/$name"
    new+=("$work/$name")
done
# Without new files the checksums, the notes and "latest" are still brought up to
# date: a run that failed after its upload left them behind.
[ "${#new[@]}" -gt 0 ] || echo "no new files for $tag"
compgen -G "$work/VocalInk-*" >/dev/null || { echo "there are no files for $tag" >&2; exit 1; }
(cd "$work" && sha256sum VocalInk-* >SHA256SUMS)

# The website links to releases/latest/download/NAME. So a release becomes the
# latest only when it has files for every system that the latest one has, and is
# not older than that one. The very first one has nothing to lose.
latest=true before=
# Says "release not found" when there is none yet; any other failure stops here.
if ! has=$(gh release view --json tagName,assets --jq '.tagName, .assets[].name' 2>"$work/error"); then
    grep -q 'release not found' "$work/error" || { cat "$work/error" >&2; exit 1; }
    has=
fi
if [ -n "$has" ]; then
    before=$(head -n 1 <<<"$has")
    [ "$(printf '%s\n' "$before" "$tag" | sort -V | tail -n 1)" = "$tag" ] || latest=false
    for system in macos windows linux; do
        if grep -q "^VocalInk-$system-" <<<"$has" && ! compgen -G "$work/VocalInk-$system-*" >/dev/null; then
            latest=false
        fi
    done
    [ "$before" = "$tag" ] && latest=true before=
fi
LATEST=$latest BEFORE=$before "$here/notes.sh" "$version" $(cd "$work" && echo VocalInk-*) >"$work/notes.md"

if [ -n "${DRY_RUN:-}" ]; then
    echo "DRY RUN: $tag at $commit (latest: $latest) would get:"
    (cd "$work" && ls -l VocalInk-* && cat SHA256SUMS)
    echo "--- notes:"
    cat "$work/notes.md"
    exit 0
fi
# A draft until the files are up, so that no link ever finds it half filled.
if [ -z "$there" ]; then
    gh release create "$tag" --draft --target "$commit" --title "VocalInk $version" --notes-file "$work/notes.md"
fi
gh release upload "$tag" ${new[@]+"${new[@]}"} "$work/SHA256SUMS" --clobber
gh release edit "$tag" --draft=false --latest="$latest" --notes-file "$work/notes.md"
