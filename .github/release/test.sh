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
"run list --workflow") # RUNS: how each system's last one ended
    for run in $RUNS; do case $run in "${4%.yml}"=*) echo "7 ${run#*=}" ;; esac; done ;;
"run view 7") echo "${STEPS:-9}" ;;
"release view --json") # the latest release
    [ -n "${LATEST:-}" ] || { echo "${NO_LATEST:-release not found}" >&2; exit 1; }
    printf '%s\n' $LATEST ;;
"release view "*)
    [ -n "${THERE:-}" ] || exit 1
    case "$*" in *isDraft*) printf '%s\n' "${DRAFT:-false}" "${BEGUN:-abc}" ;; *) printf '%s\n' $THERE ;; esac ;;
"release download "*) # GitHub does not give the files of a published one here
    [ "${DRAFT:-}" = true ] || exit 1
    for f in $THERE; do case $f in VocalInk-*) echo old >"$7/$f" ;; esac; done ;;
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

# What a failed run left as a draft; these runs are real ones.
really() {
    rm -f files/* calls
    for f in "$@"; do echo x >"files/VocalInk-$f"; done
    PATH="$work/bin:$PATH" "$here/publish.sh" 1.1.0 abc files 2>&1 && cat calls
}
draft="VocalInk-linux-x86_64.deb SHA256SUMS"
out=$(DRAFT=true THERE=$draft really linux-x86_64.deb)
check "a draft with every file is published" "release edit v1.1.0 --draft=false" "$out"
out=$(DRAFT=true THERE=$draft really windows-x64.zip)
check "a draft of this commit is completed" "VocalInk-windows-x64.zip" "$out"
# `really` left the Windows file; the draft has the Linux one.
out=$(DRAFT=true THERE=$draft DRY_RUN=1 PATH="$work/bin:$PATH" "$here/publish.sh" 1.1.0 abc files 2>&1)
check "and keeps what it had, in the checksums too" "  VocalInk-linux-x86_64.deb" "$out"
out=$(DRAFT=true BEGUN=old THERE=$draft really windows-x64.zip)
check "a draft of older code is replaced" "gh release delete v1.1.0 --yes" "$out"
check "by a new one" "gh release create v1.1.0 --draft --target abc" "$out"

# Whether the month's pull request may be proposed.
green() { if PATH="$work/bin:$PATH" "$here/green.sh" abc 2>&1; then echo "go"; else echo "stop"; fi; }
check "all green is proposed" "go" "$(RUNS="linux=success windows=success mac=success" green)"
check "a Mac that failed is not" "stop" "$(RUNS="linux=success windows=success mac=failure" green)"
check "a Mac that never got a machine does not matter" "go" "$(STEPS=0 RUNS="linux=success windows=success mac=failure" green)"
check "nor one still waiting" "go" "$(RUNS="linux=success windows=success mac=" green)"
check "Windows not finished has to wait" "stop" "$(RUNS="linux=success windows= mac=success" green)"
# "Nothing new" must reach the workflow through its pipe.
check "the monthly workflow sees every exit code" "set -o pipefail" "$(cat "$here/../workflows/monthly.yml")"
# A system is published only when its own tests and the page's have passed.
job() { awk -v head="  $1:" '$0 == head { on = 1; next } on && /^  [a-z]/ { exit } on' "$here/../workflows/release.yml"; }
for name in publish publish-mac; do
    check "$name waits for the page tests" "needs.linux-tests.result == 'success'" "$(job $name)"
done
check "which run whenever anything is built" "needs.plan.outputs.mac == 'true'" "$(job linux-tests)"
check "the Mac's own publish takes only the Mac's files" "name: mac" "$(job publish-mac)"
check "rehearsals are a group of their own" "format('rehearsal-{0}'" "$(cat "$here/../workflows/release.yml")"

# The models of the workflows: the catalog's revision and checksum, or nothing.
cat >"$work/bin/curl" <<'END'
#!/usr/bin/env bash
while [ "$1" != -o ]; do shift; done
echo "$3" >>asked
printf '%s' "${SERVED:-model}" >"$2"
END
chmod +x "$work/bin/curl"
mkdir -p repo/tools repo/src/models
cp "$here/../../tools/get-models.sh" repo/tools/
sum=$(printf model | sha256sum)
cat >repo/src/models/catalog.rs <<END
    ModelSpec {
        id: "a",
        repo: "o/r",
        revision: "r1",
        files: &[ModelFile {
            path: "a.gguf",
            sha256: "${sum%% *}",
        }],
    },
END
get() { if PATH="$work/bin:$PATH" repo/tools/get-models.sh got "$@" >get.log 2>&1; then echo "go"; else echo "stop $(cat get.log)"; fi; }
check "a model is what the catalog names" "go" "$(get a)"
check "from its revision" "https://huggingface.co/o/r/resolve/r1/a.gguf" "$(cat asked)"
check "a file with one changed byte is refused" "stop" "$(SERVED=modem get a)"
check "and does not stay" "gone" "$([ -e got/a.gguf ] || echo gone)"
check "an unknown model too" "c: not in the catalog" "$(get c)"
# The real catalog names every model that a workflow asks for.
asked=$(sed -n 's/.*get-models\.sh \("[^"]*"\|models\) //p' "$here"/../workflows/*.yml)
[ -n "$asked" ] || { echo "FAIL no workflow gets a model"; failed=1; }
for id in $asked; do
    grep -q "id: \"$id\"," "$here/../../src/models/catalog.rs" || { echo "FAIL no model $id"; failed=1; }
done
exit "$failed"
