#!/usr/bin/env bash
# Whether the tests of a commit allow a release to be proposed: Linux and Windows
# must have passed; the Mac's must not have failed, but its machines can be long
# in coming. GitHub calls a run that never got one failed too: it has no steps.
#     green.sh COMMIT
set -euo pipefail
commit=$1 green=0
for workflow in linux.yml windows.yml mac.yml; do
    run=$(gh run list --workflow "$workflow" --commit "$commit" --limit 1 --json databaseId,conclusion --jq '.[] | "\(.databaseId) \(.conclusion)"')
    read -r id result <<<"$run" || true
    if [ "$workflow $result" = "mac.yml failure" ] &&
        [ "$(gh run view "$id" --json jobs --jq '[.jobs[].steps | length] | add // 0')" = 0 ]; then
        result="no machine"
    fi
    echo "$workflow: ${result:-not finished}"
    case "$workflow:$result" in
        *:success | mac.yml: | mac.yml:cancelled | "mac.yml:no machine") ;;
        *) green=1 ;;
    esac
done
exit $green
