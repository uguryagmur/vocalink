#!/bin/sh
# /usr/bin/vocalink. On its own the program keeps models beside the writing, in
# ~/VocalInk/models. Packages keep them apart, so this says where.
exec /usr/lib/vocalink/vocalink --data "$HOME/VocalInk" \
    --models "${XDG_DATA_HOME:-$HOME/.local/share}/vocalink/models" "$@"
