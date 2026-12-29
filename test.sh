#!/bin/bash
# Every check; see tests/README.md. What needs the compiler runs first, then the
# independent tests run side by side.
# VOCALINK_PYTHON chooses the python3 that has Playwright.
# VOCALINK_MODELS is a folder with downloaded models (only read).
cd "$(dirname "$0")" || exit 1

# cmake, when it is kept inside this folder (see mac/build-app.sh).
command -v cmake >/dev/null || PATH="$PWD/.tools/bin:$PATH"
python=${VOCALINK_PYTHON:-python3}
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
failures=0
names=()
late=()

run() { # name, command...: its output and exit code go to a file
    local log="$logs/${1//[ \/]/_}"
    shift
    local start=$SECONDS
    "$@" >"$log" 2>&1
    echo $? $((SECONDS - start)) >"$log.code"
}
# As many next to each other as there are cores, and two that wait for the lock
# of `heavy`: more only makes them slower, and the browser tests unreliable.
most=$(($(getconf _NPROCESSORS_ONLN) + 2))
side() { # like run, next to the others
    names+=("$1")
    while [ "$(jobs -rp | wc -l)" -ge "$most" ]; do sleep 0.5; done
    run "$@" &
}
first() { # like run, before the others, and in the way of nothing
    names+=("$1")
    run "$@"
}
# Tests that load AI models take up to 7 GB of memory and every core: one at a
# time, also between copies of this script (two at once were slower).
heavy() {
    if command -v flock >/dev/null; then
        flock "${TMPDIR:-/tmp}/vocalink-heavy.lock" "$@"
    else
        "$@"
    fi
}

first "build" cargo build --release --locked
first "clippy" cargo clippy --release --workspace --all-targets -- -D warnings
first "build tests" cargo test --release --workspace --no-run
# The window on Linux is a program of its own that needs WebKitGTK.
if pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
    first "clippy, the window" cargo clippy --release -p vocalink --features window --all-targets -- -D warnings
    first "window tests" cargo test --release -p vocalink --features window --bin vocalink-window
else
    echo "SKIPPED the Linux window: the development files of webkit2gtk-4.1 are not installed"
fi

side "format" cargo fmt --all --check
side "types on a Mac" tests/mac-types.sh
side "types on Windows" tests/windows-types.sh
side "licences" python3 tools/third-party.py "$logs/third-party.txt"
side "release scripts" .github/release/test.sh
side "unit tests" cargo test --release --workspace --lib --bins -- --nocapture
for file in tests/*.rs; do
    suite=$(basename "$file" .rs)
    case $suite in
    # These load models.
    assistant | security)
        # They answer against a clock, and on a few cores they lose it when
        # everything else runs: then they wait for their turn.
        if [ "$(getconf _NPROCESSORS_ONLN)" -lt 8 ]; then
            late+=("$suite")
        else
            side "$suite" heavy cargo test --release --test "$suite" -- --nocapture
        fi
        ;;
    *) side "$suite tests" cargo test --release --test "$suite" -- --nocapture ;;
    esac
done
if "$python" -c 'import playwright' 2>/dev/null; then
    for part in 1/4 2/4 3/4 4/4; do
        side "page tests $part" "$python" tests/ui/run.py "$part"
    done
    for part in 1/3 2/3 3/3; do
        side "editor tests $part" "$python" tests/ui/editor.py "$part"
        side "voice tests $part" "$python" tests/ui/voice.py "$part"
    done
    for part in 1/3 2/3 3/3; do
        side "joined tests $part" "$python" tests/ui/joined.py "$part"
    done
    side "diagram tests" "$python" tests/ui/diagram.py
    side "session tests" "$python" tests/ui/session.py
    side "harness tests" "$python" tests/ui/voice/reach.py
    for part in 1/2 2/2; do
        side "AI Editing tests $part" "$python" tests/ui/editing.py "$part"
    done
    side "website" "$python" tests/site/run.py
    side "end to end" heavy "$python" tests/e2e/run.py
else
    no_browser=1
fi
wait
for suite in "${late[@]}"; do
    first "$suite" heavy cargo test --release --test "$suite" -- --nocapture
done
# Measures milliseconds, so nothing may run next to it.
if "$python" -c 'import playwright' 2>/dev/null; then
    first "editor speed" "$python" tests/ui/editor.py speed
fi

summary=()
for name in "${names[@]}"; do
    log="$logs/${name//[ \/]/_}"
    read -r code seconds <"$log.code"
    echo
    echo "=== $name"
    cat "$log"
    case $code in
    0) result=PASS ;;
    77) result=SKIP ;; # a whole script that had nothing to run with
    *)
        result=FAIL
        failures=$((failures + 1))
        ;;
    esac
    summary+=("$result  $name (${seconds}s)")
    # Parts left out inside a step.
    while IFS= read -r line; do
        summary+=("      $line")
    done < <(grep -o 'SKIPPED.*' "$log" | sort -u)
done

echo
echo "=== summary"
printf '%s\n' "${summary[@]}"
# Said at the end, or "no failures" reads as if the page had been tested.
if [ -n "${no_browser:-}" ]; then
    echo "SKIP  all browser tests: $python has no playwright; set VOCALINK_PYTHON"
fi
if [ "$failures" -gt 0 ]; then
    echo "$failures step(s) FAILED"
    exit 1
fi
echo "no failures"
