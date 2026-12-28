#!/bin/sh
# /usr/bin/vocalink. On its own the program keeps everything in the folder it is
# started from, so this says where: the same places however it is started.
exec /usr/lib/vocalink/vocalink --data "$HOME/VocalInk" \
    --models "${XDG_DATA_HOME:-$HOME/.local/share}/vocalink/models" "$@"
