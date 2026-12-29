# Asks a running program as its page does. For the workflows and scripts:
#   PORT=8740 DATA=ci-data; . tests/ask.sh
#   ask /api/docs -d '{"title":"ci"}'
#   write_down hello.wav DOCUMENT 'engine=local&model=whisper-small&lang=en'

ask() {
    local path=$1
    shift
    curl -sS --fail-with-body -m 600 -H "x-vocalink: $(cat "$DATA/session")" \
        -H 'content-type: application/json' "$@" "http://127.0.0.1:$PORT$path"
}

# A field of the JSON on stdin.
field() {
    "$(command -v python3 || command -v python)" -c 'import json, sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1" | tr -d '\r'
}

# The recording is stored first, then written down.
write_down() {
    local n
    n=$(ask "/api/docs/$2/recordings" -H 'content-type: audio/wav' --data-binary "@$1" | field n)
    ask "/api/transcribe?doc=$2&n=$n&$3" -X POST
}
