#!/bin/sh
# Installs AniNim for this user only, without administrator rights: the app in ~/.local/share/AniNim,
# its entry in the menu, and .anm scenes that open with it. Run it again to update.
# AniNim also runs from this folder, without being installed.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
app=$data/AniNim
if [ "$here" = "$app" ]; then echo "AniNim is already installed here."; exit 0; fi
mkdir -p "$app" "$data/applications" "$data/mime/packages" \
  "$data/icons/hicolor/256x256/apps" "$data/icons/hicolor/256x256/mimetypes"
# The running app keeps its old file: the new one takes its name.
cp "$here/AniNim" "$app/AniNim.new" && mv -f "$app/AniNim.new" "$app/AniNim"
cp -R "$here/addons" "$here/licenses" "$here/LICENSE" "$here/LICENSES.md" "$here/uninstall.sh" "$app/"
cp "$here/aninim.png" "$data/icons/hicolor/256x256/apps/AniNim.png"
cp "$here/aninim-scene.png" "$data/icons/hicolor/256x256/mimetypes/application-x-aninim.png"
cat > "$data/applications/AniNim.desktop" <<END
[Desktop Entry]
Type=Application
Name=AniNim
Comment=2D animation
Exec="$app/AniNim" %f
Icon=AniNim
Categories=Graphics;2DGraphics;
MimeType=application/x-aninim;
StartupWMClass=AniNim
END
cat > "$data/mime/packages/aninim.xml" <<END
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-aninim">
    <comment>AniNim scene</comment>
    <glob pattern="*.anm" weight="60"/>
  </mime-type>
</mime-info>
END
# Each of these is missing on some systems, which then do without.
update-mime-database "$data/mime" 2>/dev/null || true
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
xdg-mime default AniNim.desktop application/x-aninim 2>/dev/null || true
echo "AniNim is installed: look for it in the menu. To remove it: $app/uninstall.sh"
