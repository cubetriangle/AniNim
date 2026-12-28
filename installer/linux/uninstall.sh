#!/bin/sh
# Removes what install.sh put in place. Settings, brushes and palettes stay in ~/.config/AniNim.
set -eu
data=${XDG_DATA_HOME:-$HOME/.local/share}
app=$data/AniNim
rm -f "$app/AniNim" "$app/LICENSE" "$app/LICENSES.md" "$app/uninstall.sh" \
  "$data/applications/AniNim.desktop" "$data/mime/packages/aninim.xml" \
  "$data/icons/hicolor/256x256/apps/AniNim.png" "$data/icons/hicolor/256x256/mimetypes/application-x-aninim.png"
rm -rf "$app/addons" "$app/licenses"
rmdir "$app" 2>/dev/null || true
update-mime-database "$data/mime" 2>/dev/null || true
update-desktop-database "$data/applications" 2>/dev/null || true
echo "AniNim is removed. Its settings are kept in ${XDG_CONFIG_HOME:-$HOME/.config}/AniNim."
