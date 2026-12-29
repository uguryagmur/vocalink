#!/usr/bin/env bash
# Makes the branch `monthly-release` for the pull request into `release`: what is
# on main, a new version number, and a section of CHANGELOG.md for it. Needs a
# full clone with origin/main, origin/release and the tags. Prints the version;
# exits 3 when main has nothing that release does not.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
notes=$(mktemp -d)
trap 'rm -rf "$notes"' EXIT
# The branch below may not have it.
cp "$here/changelog.py" "$notes/changelog.py"
if [ -z "$(git log --oneline origin/release..origin/main)" ]; then
    echo "nothing new on main" >&2
    exit 3
fi
git checkout -q -B monthly-release origin/main
# release has the version numbers and notes of earlier releases, and perhaps a
# repair made there; where both changed the same lines, main is newer.
git merge -q --no-edit -X ours origin/release >&2

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
# Raised by hand already, when no release has it.
if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    old=$version
    version=${old%.*}.$((${old##*.} + 1))
    sed -i "0,/^version = \"$old\"/s//version = \"$version\"/" Cargo.toml
    sed -i "/^name = \"vocalink\"$/{n;s/\"$old\"/\"$version\"/}" Cargo.lock
fi
# The notes: those of earlier releases as they were published, and a section with
# what came under "## Next" on main since. What stood there at the last release is
# published already, perhaps in other words.
if ! git grep -qE "^## $version( |$)" origin/main -- CHANGELOG.md; then
    at() { git show "$1:CHANGELOG.md" 2>/dev/null || true; }
    at origin/release >"$notes/released.md"
    at origin/main >"$notes/now.md"
    at "$(git merge-base origin/main origin/release)" >"$notes/before.md"
    last=$(git tag --list 'v*' --sort=-v:refname | head -n 1)
    git log --no-merges --pretty='- %s' ${last:+"$last"..}origin/main >"$notes/commits.md"
    python3 "$notes/changelog.py" "$version" "$notes" >"$notes/new.md"
    cp "$notes/new.md" CHANGELOG.md
fi
git add Cargo.toml Cargo.lock CHANGELOG.md
git diff --cached --quiet || git commit -qm "Version $version, for the next release"
echo "$version"
