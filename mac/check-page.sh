#!/usr/bin/env bash
# Is the page running in the app's window?   mac/check-page.sh PORT DATA-FOLDER FILE
#
# The program tells of each file opened from outside once. When nothing is left to
# tell, the page has asked: it has loaded, may use the program, and works. When this
# script gets the answer instead, the page was not there yet, and it tries again.
set -euo pipefail
port=$1 data=$2 file=$3
ask() {
    curl -sf -b "vocalink-$port=$(cat "$data/session")" -H 'x-vocalink: 1' \
        -H 'content-type: application/json' "$@"
}
for _ in $(seq "${TRIES:-12}"); do
    ask -d "[\"$file\"]" "localhost:$port/api/files/hand" >/dev/null
    sleep 5
    if ask "localhost:$port/api/files/pending" | grep -q '"docs":\[\]'; then
        echo "the page has opened the file"
        exit 0
    fi
done
echo "no page has asked for the file"
exit 1
