#!/usr/bin/env bash
# Is the page running in the app's window?   mac/check-page.sh PORT DATA-FOLDER FILE
#
# The program tells of each file opened from outside once. When nothing is left to
# tell, the page has asked: it has loaded, may use the program, and works. When this
# script gets the answer instead, the page was not there yet, and it tries again.
set -euo pipefail
PORT=$1 DATA=$2 file=$3
. "$(dirname "$0")/../tests/ask.sh"
for _ in $(seq "${TRIES:-12}"); do
    ask /api/files/hand -d "[\"$file\"]" >/dev/null
    sleep 5
    if ask /api/files/pending | grep -q '"docs":\[\]'; then
        echo "the page has opened the file"
        exit 0
    fi
done
echo "no page has asked for the file"
exit 1
