#!/bin/bash
# Every check, one after the other; see tests/README.md.
# VOCALINK_PYTHON chooses the python3 that has Playwright.
# VOCALINK_MODELS is a folder with downloaded models (only read).
cd "$(dirname "$0")" || exit 1

# cmake, when it is kept inside this folder (see mac/build-app.sh).
command -v cmake >/dev/null || PATH="$PWD/.tools/bin:$PATH"
python=${VOCALINK_PYTHON:-python3}
log=$(mktemp)
trap 'rm -f "$log"' EXIT
summary=()
failures=0

report() { # result, name, note
    summary+=("$1  $2${3:+  ($3)}")
}

step() { # name, command...; exit 77 means skipped
    local name=$1
    shift
    echo
    echo "=== $name"
    "$@" 2>&1 | tee "$log"
    local code=${PIPESTATUS[0]}
    case $code in
    0) report PASS "$name" ;;
    77) report SKIP "$name" "$(grep '^SKIPPED' "$log" | head -n 1)" ;;
    *)
        report FAIL "$name"
        failures=$((failures + 1))
        ;;
    esac
    # Parts left out inside a step that otherwise ran.
    if [ "$code" = 0 ]; then
        while IFS= read -r line; do
            summary+=("      $line")
        done < <(grep -o 'SKIPPED.*' "$log" | sort -u)
    fi
}

browser_test() { # name, script
    if "$python" -c 'import playwright' 2>/dev/null; then
        step "$1" "$python" "$2"
    else
        report SKIP "$1" "$python has no playwright; set VOCALINK_PYTHON"
    fi
}

# The three allowed lints are old findings in src/ and llm/.
step "format" cargo fmt --all --check
step "clippy" cargo clippy --release --workspace --all-targets -- -D warnings \
    -A clippy::if_same_then_else -A clippy::needless_update -A clippy::useless_format
step "build" cargo build --release
others=()
for file in tests/*.rs; do
    name=$(basename "$file" .rs)
    [ "$name" = security ] || others+=(--test "$name")
done
step "cargo test" cargo test --release --workspace --bins "${others[@]}" -- --nocapture
browser_test "page tests (server routes faked)" tests/ui/run.py
browser_test "end to end (real server)" tests/e2e/run.py
step "security" cargo test --release --test security -- --nocapture

echo
echo "=== summary"
printf '%s\n' "${summary[@]}"
if [ "$failures" -gt 0 ]; then
    echo "$failures step(s) FAILED"
    exit 1
fi
echo "no failures"
