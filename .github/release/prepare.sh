#!/usr/bin/env bash
# Makes the branch `monthly-release` for the pull request into `release`: what is
# on main, a new version number, and a section of CHANGELOG.md for it. Needs a
# full clone with origin/main, origin/release and the tags. Prints the version;
# exits 3 when main has nothing that release does not.
set -euo pipefail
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
[ -e CHANGELOG.md ] || printf '# What is new in VocalInk\n' >CHANGELOG.md
if ! grep -qE "^## $version( |$)" CHANGELOG.md; then
    if grep -qx '## Next' CHANGELOG.md; then
        sed -i "s/^## Next$/## $version/" CHANGELOG.md
    else
        last=$(git tag --list 'v*' --sort=-v:refname | head -n 1)
        {
            echo "## $version"
            echo
            # For the owner to put into plain words before merging.
            git log --no-merges --pretty='- %s' ${last:+"$last"..}HEAD
            echo
        } >"${TMPDIR:-/tmp}/section.md"
        # Above the newest section, or at the end of a file without one.
        awk -v section="${TMPDIR:-/tmp}/section.md" '
            function put() { while ((getline line < section) > 0) print line; done = 1 }
            /^## / && !done { put() }
            { print }
            END { if (!done) { print ""; put() } }' CHANGELOG.md >CHANGELOG.new
        mv CHANGELOG.new CHANGELOG.md
    fi
fi
git add Cargo.toml Cargo.lock CHANGELOG.md
git diff --cached --quiet || git commit -qm "Version $version, for the next release"
echo "$version"
