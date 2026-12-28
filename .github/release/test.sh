#!/usr/bin/env bash
# The release scripts against a stand-in for `gh`: nothing is asked of GitHub.
#     LATEST is what the latest release has, THERE what the one in hand has.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin" "$work/files"
printf '## 1.1.0\n\n- Something new.\n' >"$work/CHANGELOG.md"
cat >"$work/bin/gh" <<'END'
#!/usr/bin/env bash
case "$1 $2 $3" in
"release view --json") # the latest release
    [ -n "${LATEST:-}" ] || { echo "${NO_LATEST:-release not found}" >&2; exit 1; }
    printf '%s\n' $LATEST ;;
"release view "*) [ -n "${THERE:-}" ] && printf '%s\n' $THERE ;;
"release download "*) exit 1 ;; # GitHub did not give the files
*) echo "gh $*" >>calls ;;
esac
END
chmod +x "$work/bin/gh"
cd "$work"
failed=0
publish() { # files...: what a dry run says
    rm -f files/*
    for f in "$@"; do echo x >"files/VocalInk-$f"; done
    PATH="$work/bin:$PATH" DRY_RUN=1 "$here/publish.sh" 1.1.0 abc files 2>&1
}
check() { # name, wanted text, output
    if grep -qF -- "$2" <<<"$3"; then echo "ok $1"; else
        echo "FAIL $1: no \"$2\" in:"; echo "$3"; failed=1
    fi
}
all="v1.0.0 VocalInk-macos-arm64.zip VocalInk-windows-x64.zip VocalInk-linux-x86_64.deb"
out=$(publish windows-x64.zip linux-x86_64.deb)
check "the first release is the latest without a Mac" "(latest: true)" "$out"
check "its notes name what is missing" "Not in this release (yet): Mac." "$out"
out=$(LATEST=$all publish windows-x64.zip linux-x86_64.deb)
check "a release that lacks a system does not take the links" "(latest: false)" "$out"
check "its notes say which the website gives" "those of v1.0.0" "$out"
out=$(LATEST=$all publish windows-x64.zip linux-x86_64.deb macos-arm64.zip)
check "a whole release is the latest" "(latest: true)" "$out"
out=$(LATEST="v2.0.0 VocalInk-linux-x86_64.deb" publish linux-x86_64.deb)
check "an old release run again stays old" "(latest: false)" "$out"
if out=$(LATEST= NO_LATEST="HTTP 502" publish linux-x86_64.deb); then code=0; else code=$?; fi
check "not knowing the latest stops" "1 HTTP 502" "$code $out"
if out=$(THERE="VocalInk-linux-x86_64.deb SHA256SUMS" publish macos-arm64.zip); then code=0; else code=$?; fi
check "a failed download stops, before SHA256SUMS forgets a file" "1" "$code"
[ ! -e calls ] || { echo "FAIL a dry run changed something:"; cat calls; failed=1; }
exit "$failed"
