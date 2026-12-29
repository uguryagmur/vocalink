#!/bin/sh
# Removes what install.sh put there. Writing and models are never touched.
set -eu
share=${XDG_DATA_HOME:-$HOME/.local/share}
# The window's own files: its size, and choices such as the theme.
rm -rf "$share/vocalink/app" "$share/vocalink/window"
rm -f "$HOME/.local/bin/vocalink" "$share/applications/vocalink.desktop" \
    "$share/icons/hicolor/scalable/apps/vocalink.svg" "$share/vocalink/uninstall.sh"
update-desktop-database "$share/applications" 2>/dev/null || true
echo "VocalInk is removed. Your writing is still in $HOME/VocalInk,"
echo "and downloaded models in $share/vocalink/models."
echo "Delete those two folders to remove them too. The window's cache may also be"
echo "left, in ${XDG_CACHE_HOME:-$HOME/.cache}/vocalink."
