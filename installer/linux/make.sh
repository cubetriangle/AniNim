#!/bin/sh
# Makes dist/AniNim-<version>-linux.tar.gz from app/target/release/AniNim.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
name=AniNim-$version-linux
rm -rf "dist/$name"
mkdir -p "dist/$name"
cp app/target/release/AniNim "dist/$name/"
cp -R addons LICENSE app/assets/LICENSES.md app/assets/licenses "dist/$name/"
cp installer/linux/install.sh installer/linux/uninstall.sh installer/linux/aninim.png installer/linux/aninim-scene.png "dist/$name/"
chmod 755 "dist/$name/AniNim" "dist/$name/install.sh" "dist/$name/uninstall.sh"
tar -C dist -czf "dist/$name.tar.gz" "$name"
