#!/bin/sh
# Installs VocalInk for this user only, under ~/.local. Nothing needs root.
set -eu
from=$(cd "$(dirname "$0")" && pwd)
share=${XDG_DATA_HOME:-$HOME/.local/share}
app=$share/vocalink/app
bin=$HOME/.local/bin/vocalink

mkdir -p "$app" "$HOME/.local/bin" "$share/applications" "$share/icons/hicolor/scalable/apps"
# Removed first: a running program cannot be written over.
rm -f "$app/vocalink" "$app/vocalink-window" "$app/vocalink-assistant"
cp "$from/vocalink" "$from/vocalink-window" "$from/vocalink-assistant" \
    "$from/LICENSE" "$from/THIRD-PARTY.txt" "$app/"
cp "$from/uninstall.sh" "$share/vocalink/"
cp "$from/vocalink.svg" "$share/icons/hicolor/scalable/apps/"

# On its own the program keeps everything in the folder it is started from, so
# the command says where: the same places however it is started.
cat > "$bin" <<END
#!/bin/sh
exec "$app/vocalink" --data "\$HOME/VocalInk" --models "$share/vocalink/models" "\$@"
END
chmod +x "$bin" "$share/vocalink/uninstall.sh"
# Quoted, as the desktop file format asks, for home folders with a space.
sed "s|@BIN@|\"$bin\"|" "$from/vocalink.desktop" > "$share/applications/vocalink.desktop"
# Or it is missing under "Open with" until something else updates the list.
update-desktop-database "$share/applications" 2>/dev/null || true

echo "Installed. Open VocalInk from your applications menu, or run: $bin"
